/*
 * Sluice breaker monitor: a read-only live view of one Sluice breaker on
 * Stellar testnet, drawn as a waterworks mimic panel.
 *
 * Data comes from the public testnet RPC. View calls are simulated (never
 * signed or sent) and the breaker's events are polled every few seconds.
 * No build step: this file runs as is, with the Stellar SDK from a CDN.
 */
(() => {
  'use strict';

  const RPC_URL = 'https://soroban-testnet.stellar.org';
  const EXPLORER = 'https://stellar.expert/explorer/testnet';
  // Simulation needs a source account, but it does not have to exist.
  const SIM_SOURCE = 'GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF';
  const POLL_MS = 5000;
  const EVENTS_PER_PAGE = 100;
  // The RPC scans a limited number of ledgers per request, so reading its
  // whole history (about 7 days) takes a dozen requests.
  const MAX_EVENT_PAGES = 60;
  const LOG_MAX = 80;

  // The run recorded in deployments/testnet.json, shown when the URL names no contracts.
  const RECORDED_RUN = {
    breaker: 'CDCNV46BUISS2YKX2EXB5AC4SOC36Z77QNQSTWI2O24FGPRXWEKTKX7G',
    vault: 'CBAODZNRZUM3YOJQOI6MOV4TL7XTUHQKPMEXA7Z3KAMU4JKMYNLK36F2',
    token: 'CDLZFC3SYJYDZT7K67VZ75HPJVIEUVNIXF47ZG2FB2RMQQVU2HHGCYSC',
  };

  // contracts/breaker/src/errors.rs
  const ERROR_NAMES = {
    1: 'NotProtected',
    2: 'NotConfigured',
    3: 'InvalidAmount',
    4: 'InvalidLimit',
    5: 'NotReceived',
    6: 'RateLimited',
    7: 'Tripped',
    8: 'ClaimNotFound',
    9: 'ClaimNotReady',
    10: 'ClaimFrozen',
    11: 'AlreadyFrozen',
    12: 'Unauthorized',
    13: 'NoPendingAdmin',
    14: 'InvalidRecipient',
    15: 'InvalidDuration',
    16: 'Overflow',
  };

  const CLAIM_STATES = {
    held: 'Held',
    frozen: 'Frozen',
    paid: 'Paid out',
    released: 'Released',
    refunded: 'Refunded',
  };

  // Geometry shared with the SVG in index.html.
  const VESSEL_HEIGHT = 217;
  const GAUGE = { x: 860, width: 60, bottom: 310, height: 220, marks: 10 };
  const GATE_TRAVEL = 40;

  const $ = (id) => document.getElementById(id);
  const S = window.StellarSdk;

  const state = {
    ids: null,
    token: { decimals: 7, symbol: 'XLM' },
    limit: null,
    limitStale: true,
    status: null,
    unconfigured: false,
    vaultBalance: null,
    capacity: 1n,
    claims: new Map(),
    log: [],
    seenEvents: new Set(),
    cursor: null,
    startLedger: null,
    retentionDays: null,
    eventsLoaded: false,
    problem: null,
    syncError: null,
    syncedAt: null,
  };

  class ContractError extends Error {
    constructor(code) {
      super(ERROR_NAMES[code] || `contract error #${code}`);
      this.code = code;
    }
  }

  // ---------------------------------------------------------------- formatting

  const GROUPED = new Intl.NumberFormat('en-US');

  function fmtAmount(value) {
    let v = BigInt(value);
    const negative = v < 0n;
    if (negative) v = -v;
    const unit = 10n ** BigInt(state.token.decimals);
    const cents = ((v % unit) * 100n) / unit;
    return `${negative ? '-' : ''}${GROUPED.format(v / unit)}.${cents.toString().padStart(2, '0')}`;
  }

  const amt = (value) => `${fmtAmount(value)} ${state.token.symbol}`;

  const short = (address) => `${address.slice(0, 4)}…${address.slice(-4)}`;

  // What the protected contract is called on the page: "vault" unless the link
  // names it (the replay's pool B opens with ?name=pool).
  const noun = () => state.ids.name || 'vault';
  const capitalised = (text) => text.charAt(0).toUpperCase() + text.slice(1);

  const who = (address) => (address === state.ids.vault ? `the ${noun()}` : short(address));

  function clock(when) {
    const date = when instanceof Date ? when : new Date(Number(when) * 1000);
    return date.toLocaleTimeString([], {
      hour: '2-digit',
      minute: '2-digit',
      second: '2-digit',
      hour12: false,
    });
  }

  function countdown(seconds) {
    const s = Math.max(0, Math.ceil(seconds));
    const h = Math.floor(s / 3600);
    const m = Math.floor((s % 3600) / 60);
    const pad = (n) => String(n).padStart(2, '0');
    return h > 0 ? `${h}:${pad(m)}:${pad(s % 60)}` : `${m}:${pad(s % 60)}`;
  }

  function duration(seconds) {
    const s = Number(seconds);
    if (s >= 86400 && s % 86400 === 0) return s === 86400 ? '1 day' : `${s / 86400} days`;
    if (s >= 3600 && s % 3600 === 0) return `${s / 3600} h`;
    if (s >= 60 && s % 60 === 0) return `${s / 60} min`;
    return `${s} s`;
  }

  function per(seconds) {
    const s = Number(seconds);
    if (s === 3600) return 'hour';
    if (s === 86400) return 'day';
    return duration(s);
  }

  function limitText(limit) {
    const pct = Number(limit.max_bps) / 100;
    return (
      `${pct}% of the ${noun()}'s balance per ${per(limit.window)}, ` +
      `at least ${amt(limit.min_allowance)}. An outflow over the limit is held for ` +
      `${duration(limit.hold_period)} before anyone can pay it out, ` +
      `and closes the gate for ${duration(limit.cooldown)}`
    );
  }

  const nowSeconds = () => Date.now() / 1000;

  function ratio(part, whole) {
    if (whole <= 0n) return 0;
    const r = Number((BigInt(part) * 10000n) / BigInt(whole)) / 10000;
    return Math.min(1, Math.max(0, r));
  }

  const firstLine = (text) => String(text).split('\n')[0].slice(0, 200);

  // ---------------------------------------------------------------- contracts

  function readIds() {
    const query = new URLSearchParams(window.location.search);
    if (!query.get('breaker') && !query.get('vault')) return { ...RECORDED_RUN, recorded: true };
    const name = (query.get('name') || '').trim().toLowerCase();
    const ids = {
      breaker: (query.get('breaker') || '').trim(),
      vault: (query.get('vault') || '').trim(),
      token: (query.get('token') || RECORDED_RUN.token).trim(),
      name: /^[a-z][a-z ]{0,23}$/.test(name) ? name : 'vault',
    };
    const problem = validateIds(ids);
    return problem ? { problem } : ids;
  }

  function validateIds(ids) {
    if (!S.StrKey.isValidContract(ids.breaker)) {
      return 'The breaker address is not a contract ID. Contract IDs start with C and are 56 characters long.';
    }
    if (!S.StrKey.isValidContract(ids.vault) && !S.StrKey.isValidEd25519PublicKey(ids.vault)) {
      return 'The protected contract address is not a valid Stellar address.';
    }
    if (!S.StrKey.isValidContract(ids.token)) {
      return 'The token address is not a contract ID. For XLM, use its contract ID (it starts with C).';
    }
    return null;
  }

  let rpc;

  const address = (value) => new S.Address(value).toScVal();

  async function view(contractId, method, ...args) {
    const tx = new S.TransactionBuilder(new S.Account(SIM_SOURCE, '0'), {
      fee: S.BASE_FEE,
      networkPassphrase: S.Networks.TESTNET,
    })
      .addOperation(new S.Contract(contractId).call(method, ...args))
      .setTimeout(S.TimeoutInfinite)
      .build();
    const sim = await rpc.simulateTransaction(tx);
    if (S.rpc.Api.isSimulationError(sim)) {
      const code = /Error\(Contract, #(\d+)\)/.exec(sim.error);
      if (code) throw new ContractError(Number(code[1]));
      if (/MissingValue|non-?existing|non-?existent/i.test(sim.error)) {
        const missing = new Error(`No contract at ${short(contractId)} on testnet.`);
        missing.missing = true;
        throw missing;
      }
      throw new Error(firstLine(sim.error));
    }
    return S.scValToNative(sim.result.retval);
  }

  async function loadToken() {
    const [decimals, symbol] = await Promise.all([
      view(state.ids.token, 'decimals'),
      view(state.ids.token, 'symbol'),
    ]);
    state.token = { decimals: Number(decimals), symbol: symbol === 'native' ? 'XLM' : symbol };
  }

  async function pollStatus() {
    const { breaker, vault, token } = state.ids;
    const [status, balance] = await Promise.all([
      view(breaker, 'status', address(vault), address(token)).catch((err) => err),
      view(token, 'balance', address(vault)),
    ]);
    if (status instanceof ContractError && status.code === 2) {
      state.status = null;
      state.unconfigured = true;
    } else if (status instanceof Error) {
      throw status;
    } else {
      state.status = status;
      state.unconfigured = false;
    }
    state.vaultBalance = BigInt(balance);
    if (state.limitStale) {
      state.limit = await view(breaker, 'limit', address(vault), address(token));
      state.limitStale = false;
    }
  }

  // ---------------------------------------------------------------- events

  // A paging cursor is a TOID: the ledger sequence sits in its top 32 bits.
  function cursorLedger(cursor) {
    try {
      return Number(BigInt(String(cursor).split('-')[0]) >> 32n);
    } catch {
      return Number.NaN;
    }
  }

  async function findStartLedger() {
    const health = await rpc.getHealth();
    // A little after the oldest ledger, which moves while we ask.
    state.startLedger = health.oldestLedger + 20;
    state.retentionDays = Math.max(1, Math.round((health.ledgerRetentionWindow * 5) / 86400));
  }

  async function pollEvents() {
    if (state.startLedger === null) await findStartLedger();
    const filters = [{ type: 'contract', contractIds: [state.ids.breaker] }];
    for (let page = 0; page < MAX_EVENT_PAGES; page += 1) {
      const request = state.cursor
        ? { filters, cursor: state.cursor, limit: EVENTS_PER_PAGE }
        : { filters, startLedger: state.startLedger, limit: EVENTS_PER_PAGE };
      let response;
      try {
        response = await rpc.getEvents(request);
      } catch (err) {
        if (!state.cursor && /ledger/i.test(String(err && err.message))) {
          state.startLedger = null; // history moved on; ask again next time
        }
        throw err;
      }
      for (const event of response.events) applyEvent(event);
      if (response.cursor) state.cursor = response.cursor;
      const scanned = cursorLedger(response.cursor);
      const caughtUp = Number.isNaN(scanned) || scanned >= response.latestLedger;
      if (response.events.length < EVENTS_PER_PAGE && caughtUp) break;
    }
    state.eventsLoaded = true;
  }

  function applyEvent(event) {
    if (state.seenEvents.has(event.id)) return;
    state.seenEvents.add(event.id);
    const [name, ...topics] = event.topic.map((t) => S.scValToNative(t));
    const data = S.scValToNative(event.value) || {};
    const text = describe(name, topics, data, event);
    if (!text) return;
    state.log.unshift({
      text,
      at: new Date(event.ledgerClosedAt),
      tx: event.txHash,
      tripped: name === 'tripped' || name === 'manual_trip',
      fresh: state.eventsLoaded,
    });
    if (state.log.length > LOG_MAX) state.log.length = LOG_MAX;
  }

  const ours = (topics) => topics[0] === state.ids.vault && topics[1] === state.ids.token;

  // Applies one breaker event to the claims and returns its log line, or null
  // if the event is about another protected contract or token.
  function describe(name, topics, d, event) {
    const at = new Date(event.ledgerClosedAt);
    switch (name) {
      case 'outflow_sent':
        return ours(topics) ? `Paid ${amt(d.amount)} to ${who(d.to)}.` : null;
      case 'outflow_checked':
        return ours(topics) ? `Allowed ${amt(d.amount)} (check mode).` : null;
      case 'outflow_held': {
        if (!ours(topics)) return null;
        const id = BigInt(d.id);
        state.claims.set(id, {
          id,
          to: d.to,
          amount: BigInt(d.amount),
          releaseAt: Number(d.release_at),
          state: 'held',
          at,
        });
        return `Held ${amt(d.amount)} for ${who(d.to)} as claim #${id}.`;
      }
      case 'tripped':
        if (!ours(topics)) return null;
        return (
          `Gate closed: ${amt(d.attempted)} would have gone over the limit ` +
          `(${amt(d.used)} of ${amt(d.allowance)} already sent). ` +
          `Every outflow is held until ${clock(d.until)}.`
        );
      case 'manual_trip':
        return ours(topics) ? `${short(d.by)} closed the gate by hand until ${clock(d.until)}.` : null;
      case 'trip_reset':
        return ours(topics) ? 'The admin reopened the gate.' : null;
      case 'claim_frozen':
        return updateClaim(topics[0], 'frozen', at, (c) => `Claim #${c.id} frozen by ${short(d.by)}.`);
      case 'claim_paid':
        return updateClaim(topics[0], 'paid', at, (c) => `Claim #${c.id} paid out: ${amt(d.amount)} to ${who(d.to)}.`);
      case 'claim_released':
        return updateClaim(topics[0], 'released', at, (c) => `The admin released claim #${c.id}: ${amt(d.amount)} to ${who(d.to)}.`);
      case 'claim_refunded':
        return updateClaim(topics[0], 'refunded', at, (c) => `Claim #${c.id} refunded: ${amt(d.amount)} back to ${who(d.protocol)}.`);
      case 'limit_set':
        if (!ours(topics)) return null;
        state.limitStale = true;
        return `Limit set: ${limitText(d.limit)}.`;
      case 'limit_removed':
        if (!ours(topics)) return null;
        state.limitStale = true;
        return 'Limit removed. Outflows fail until the admin sets a new one.';
      case 'protected_set':
        if (topics[0] !== state.ids.vault) return null;
        return d.enabled
          ? `The ${noun()} is now protected by this breaker.`
          : `The ${noun()} is no longer protected.`;
      case 'guardian_set':
        return `Guardian set to ${short(d.guardian)}.`;
      case 'admin_proposed':
        return `${short(d.admin)} was proposed as the new admin.`;
      case 'admin_accepted':
        return `${short(d.admin)} is now the admin.`;
      default:
        return null;
    }
  }

  function updateClaim(rawId, claimState, at, line) {
    const claim = state.claims.get(BigInt(rawId));
    if (!claim) return null; // another contract's claim, or held before the RPC's history
    claim.state = claimState;
    claim.settledAt = at;
    return line(claim);
  }

  // ---------------------------------------------------------------- rendering

  function trippedFor() {
    if (!state.status) return 0;
    return Number(state.status.tripped_until) - nowSeconds();
  }

  function liveClaims() {
    return [...state.claims.values()].filter((c) => c.state === 'held' || c.state === 'frozen');
  }

  function link(href, text, title) {
    const a = document.createElement('a');
    a.href = href;
    a.textContent = text;
    a.target = '_blank';
    a.rel = 'noopener';
    if (title) a.title = title;
    return a;
  }

  function renderWatching() {
    const { breaker, vault, token, recorded } = state.ids;
    const p = $('watching');
    p.replaceChildren(
      'Watching breaker ',
      link(`${EXPLORER}/contract/${breaker}`, short(breaker), breaker),
      `, which protects the ${noun()} `,
      link(`${EXPLORER}/contract/${vault}`, short(vault), vault),
      ` for ${state.token.symbol}`,
      ' (',
      link(`${EXPLORER}/contract/${token}`, short(token), token),
      ').',
      recorded ? ' This is the recorded demo run; run ./scripts/demo.sh to watch your own.' : '',
    );
    const form = $('other-form');
    form.breaker.value = breaker;
    form.vault.value = vault;
    form.token.value = token;
    $('vault-name').textContent = capitalised(noun());
    $('r-vault-name').textContent = capitalised(noun());
    $('mimic-title').textContent = `Where the ${noun()}'s money is going`;
  }

  function setWord(text, kind) {
    const word = $('state-word');
    word.textContent = text;
    word.classList.toggle('is-tripped', kind === 'tripped');
    word.classList.toggle('is-problem', kind === 'problem');
  }

  function renderState() {
    const line = $('state-line');
    $('limit-line').textContent = state.limit ? `Limit: ${limitText(state.limit)}.` : '';
    if (state.problem) {
      setWord(state.problem.word, 'problem');
      line.textContent = state.problem.text;
      return;
    }
    if (state.unconfigured) {
      setWord('No limit', 'problem');
      line.textContent =
        `This breaker has no limit for this ${noun()} and token, so it refuses every outflow until the admin sets one.`;
      return;
    }
    if (!state.status) {
      setWord('Connecting');
      line.textContent = 'Reading the breaker from Stellar testnet.';
      return;
    }
    const left = trippedFor();
    if (left > 0) {
      setWord('Tripped', 'tripped');
      line.textContent =
        `Every outflow is held in escrow until ${clock(state.status.tripped_until)}, ` +
        `${countdown(left)} from now.`;
    } else {
      setWord('Open');
      line.textContent =
        `Outflows go straight through while they fit the limit: ${amt(state.status.remaining)} ` +
        'left in this window. The first outflow over that closes the gate.';
    }
  }

  function setLevel(id, level, height) {
    $(id).style.transform = `translateY(${(height * (1 - level)).toFixed(1)}px)`;
  }

  function buildGaugeMarks() {
    const marks = $('gauge-marks');
    const segment = GAUGE.height / GAUGE.marks;
    for (let i = 0; i < GAUGE.marks; i += 1) {
      // The E-shaped marks of a staff gauge, alternating sides.
      const top = GAUGE.bottom - (i + 1) * segment + 1;
      const x = GAUGE.x + (i % 2 === 0 ? 6 : GAUGE.width / 2 + 2);
      const path = document.createElementNS('http://www.w3.org/2000/svg', 'path');
      path.setAttribute('d', `M${x} ${top}h22v3h-18v5.5h14v3h-14v5.5h18v3h-22z`);
      path.setAttribute('class', 'gauge-mark');
      path.dataset.level = String((i + 0.5) / GAUGE.marks);
      marks.append(path);
    }
  }

  function renderMimic() {
    const svg = $('mimic');
    const status = state.status;
    const vault = state.vaultBalance ?? 0n;
    const escrow = status ? BigInt(status.escrowed) : 0n;
    const held = liveClaims().length;
    const tripped = trippedFor() > 0;

    // Vault and escrow share one scale, so refunds visibly move water back.
    if (vault + escrow > state.capacity) state.capacity = vault + escrow;
    setLevel('vault-water', ratio(vault, state.capacity), VESSEL_HEIGHT);
    setLevel('escrow-water', ratio(escrow, state.capacity), VESSEL_HEIGHT);

    svg.classList.toggle('is-tripped', tripped);
    $('gate-leaf').style.transform = tripped ? `translateY(${GATE_TRAVEL}px)` : '';
    $('out-pipe').classList.toggle('is-empty', tripped || state.unconfigured);
    $('escrow-pipe').classList.toggle('is-empty', escrow === 0n);

    const hasData = state.vaultBalance !== null;
    const gateText = !status ? '' : tripped ? 'Gate closed' : 'Gate open';
    const sent = status ? BigInt(status.used) : 0n;
    $('vault-value').textContent = hasData ? amt(vault) : '';
    $('escrow-value').textContent = status ? amt(escrow) : '';
    $('escrow-name').textContent = held === 1 ? 'Held in escrow, 1 claim' : `Held in escrow, ${held} claims`;
    $('sent-value').textContent = status ? amt(sent) : '';
    $('gate-label').textContent = gateText;

    $('r-vault').textContent = hasData ? amt(vault) : '…';
    $('r-gate').textContent = gateText || '…';
    $('r-gate').classList.toggle('is-tripped', tripped);
    $('r-escrow').textContent = status ? amt(escrow) : '…';
    $('r-escrow-name').textContent = $('escrow-name').textContent;
    $('r-sent').textContent = status ? amt(sent) : '…';
    $('r-sent-name').textContent = status ? `Sent this window (limit ${fmtAmount(status.allowance)})` : 'Sent this window';

    // Staff gauge: what was sent this window against the limit (red line).
    const limitGroup = $('limit');
    if (status) {
      const allowance = BigInt(status.allowance);
      const top = sent > allowance ? sent : allowance;
      const scale = top > 0n ? (top * 5n) / 4n : 1n;
      const limitLevel = ratio(allowance, scale);
      setLevel('gauge-water', ratio(sent, scale), GAUGE.height);
      limitGroup.hidden = false;
      limitGroup.style.transform = `translateY(${(GAUGE.bottom - GAUGE.height * limitLevel).toFixed(1)}px)`;
      $('limit-label').textContent = `limit ${fmtAmount(allowance)}`;
      for (const mark of $('gauge-marks').children) {
        mark.classList.toggle('is-over', Number(mark.dataset.level) > limitLevel);
      }
    } else {
      limitGroup.hidden = true;
      setLevel('gauge-water', 0, GAUGE.height);
    }

    $('mimic-desc').textContent = status
      ? `The ${noun()} holds ${amt(vault)}. The gate is ${tripped ? 'closed' : 'open'}. ` +
        `${amt(escrow)} is held in escrow in ${held} ${held === 1 ? 'claim' : 'claims'}. ` +
        `${amt(sent)} was sent this window, against a limit of ${amt(status.allowance)}.`
      : 'Waiting for data from testnet.';
  }

  function payoutText(claim) {
    switch (claim.state) {
      case 'held': {
        const wait = claim.releaseAt - nowSeconds();
        return wait > 0 ? `Anyone can pay it out in ${countdown(wait)}` : 'Anyone can pay it out now';
      }
      case 'frozen':
        return 'Only the admin can release or refund it';
      case 'paid':
        return `Paid at ${clock(claim.settledAt)}`;
      case 'released':
        return `Released at ${clock(claim.settledAt)}`;
      case 'refunded':
        return `Returned to the ${noun()} at ${clock(claim.settledAt)}`;
      default:
        return '';
    }
  }

  function cell(text, className, title) {
    const td = document.createElement('td');
    td.textContent = text;
    if (className) td.className = className;
    if (title) td.title = title;
    return td;
  }

  function renderClaims() {
    const claims = [...state.claims.values()].sort((a, b) => (a.id < b.id ? -1 : 1));
    const rows = claims.map((claim) => {
      const tr = document.createElement('tr');
      tr.className = `claim--${claim.state}`;
      tr.append(
        cell(`#${claim.id}`),
        cell(who(claim.to), 'who', claim.to),
        cell(amt(claim.amount), 'num'),
        cell(CLAIM_STATES[claim.state], 'state'),
        cell(payoutText(claim)),
      );
      return tr;
    });
    $('claims-body').replaceChildren(...rows);
    $('claims-table').hidden = rows.length === 0;
    $('claims-empty').hidden = rows.length > 0;
  }

  let renderedLogSize = -1;
  let renderedLogHead = null;

  function renderLog() {
    if (state.log.length === renderedLogSize && state.log[0] === renderedLogHead) return;
    renderedLogSize = state.log.length;
    renderedLogHead = state.log[0];
    const items = state.log.map((entry) => {
      const li = document.createElement('li');
      li.classList.toggle('is-new', entry.fresh);
      li.classList.toggle('is-tripped', entry.tripped);
      entry.fresh = false;
      const text = document.createElement('span');
      text.textContent = entry.text;
      li.append(link(`${EXPLORER}/tx/${entry.tx}`, clock(entry.at), 'Open this transaction on stellar.expert'), text);
      return li;
    });
    $('log').replaceChildren(...items);
    const empty = $('log-empty');
    empty.hidden = items.length > 0;
    if (!state.eventsLoaded) {
      empty.textContent = 'Reading events.';
    } else {
      empty.textContent =
        `No events from this breaker in the testnet RPC's history (about the last ` +
        `${state.retentionDays} ${state.retentionDays === 1 ? 'day' : 'days'}). ` +
        'Run ./scripts/demo.sh and open the link it prints to watch a run live.';
    }
  }

  function renderSync() {
    const sync = $('sync');
    sync.classList.toggle('is-error', Boolean(state.syncError));
    if (state.syncError) {
      sync.textContent = `Can't reach testnet: ${firstLine(state.syncError.message)}. Retrying every 5 s.`;
    } else if (document.hidden) {
      sync.textContent = 'Paused while this tab is hidden';
    } else if (state.syncedAt) {
      sync.textContent = `Live, last read at ${clock(state.syncedAt)}`;
    }
  }

  function render() {
    renderState();
    renderMimic();
    renderClaims();
    renderLog();
    renderSync();
  }

  // ---------------------------------------------------------------- polling

  let timer = null;

  async function poll() {
    clearTimeout(timer);
    if (document.hidden) {
      renderSync();
      return;
    }
    try {
      await Promise.all([pollStatus(), pollEvents()]);
      state.problem = null;
      state.syncError = null;
      state.syncedAt = new Date();
    } catch (err) {
      if (err && err.missing) {
        state.problem = {
          word: 'Not found',
          text:
            `There is no breaker at ${short(state.ids.breaker)} on testnet, or the ${noun()} or ` +
            'token is missing. Testnet is reset from time to time; run ./scripts/demo.sh to ' +
            'deploy a fresh breaker, then open the link it prints.',
        };
      } else {
        state.syncError = err instanceof Error ? err : new Error(String(err));
      }
    }
    render();
    timer = setTimeout(poll, POLL_MS);
  }

  function watchForm() {
    $('other-form').addEventListener('submit', (event) => {
      event.preventDefault();
      const form = event.currentTarget;
      const ids = {
        breaker: form.breaker.value.trim(),
        vault: form.vault.value.trim(),
        token: form.token.value.trim(),
      };
      // Keep the page's name for the contract while it is the same contract.
      if (ids.vault === state.ids.vault && noun() !== 'vault') ids.name = noun();
      const problem = validateIds(ids);
      const error = $('form-error');
      error.hidden = !problem;
      error.textContent = problem || '';
      if (!problem) window.location.search = new URLSearchParams(ids).toString();
    });
  }

  async function start() {
    if (!S) {
      setWord('No connection', 'problem');
      $('state-line').textContent =
        'The Stellar SDK did not load from cdn.jsdelivr.net. Check your connection or content blocker, then reload.';
      return;
    }
    rpc = new S.rpc.Server(RPC_URL);
    state.ids = readIds();
    watchForm();
    if (state.ids.problem) {
      setWord('Check the link', 'problem');
      $('state-line').textContent = state.ids.problem;
      $('other').open = true;
      return;
    }
    buildGaugeMarks();
    try {
      await loadToken();
    } catch {
      // Keep the XLM defaults; the next poll reports the connection problem.
    }
    renderWatching();
    document.addEventListener('visibilitychange', () => {
      if (!document.hidden) poll();
      else renderSync();
    });
    setInterval(() => {
      renderState();
      renderMimic();
      renderClaims();
    }, 1000);
    poll();
  }

  start();
})();
