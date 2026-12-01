// Runs the release EXE with fresh account storage and synthetic credentials.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { once } from 'node:events';
import { mkdir, mkdtemp, readFile, readdir, realpath, rm, writeFile } from 'node:fs/promises';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { setTimeout as delay } from 'node:timers/promises';

assert(process.argv[2], 'Pass the path to funding-terminal-desktop.exe');
const executable = path.resolve(process.argv[2]);
const temporaryRoot = await realpath(tmpdir());
const profile = await mkdtemp(path.join(temporaryRoot, 'funding-accounts-qa-'));
const paper = path.join(profile, 'paper');
const databasePath = path.join(paper, 'accounts.sqlite3');
const legacyPath = path.join(paper, 'profile.sqlite3');
const legacyMarker = `Untouched QA file ${randomUUID()}`;
const markers = ['key', 'secret', 'phrase'].map((part) => `qa-${part}-${randomUUID()}`);
const connectedOnlyControl = `[...document.querySelectorAll('label')]
  .find(node => node.textContent.trim() === 'Только подключённые биржи')?.control`;
const filterDetails = `document.querySelector('details#market-filter-settings')`;
const accountDetails = `document.querySelector('details#exchange-settings')`;
const exampleButton = `[...document.querySelectorAll('button')]
  .find(node => node.textContent.trim() === 'Учебный пример 100 USDT')`;
let child;
let logs = '';
let socket;
let connection;
const boundRoutes = new Map();

async function start() {
  const listener = createServer();
  listener.listen(0, '127.0.0.1');
  await once(listener, 'listening');
  const { port } = listener.address();
  listener.close();
  await once(listener, 'close');
  child = spawn(executable, [], {
    windowsHide: true,
    env: {
      ...process.env,
      FUNDING_TERMINAL_DATA_DIR: profile,
      WEBVIEW2_USER_DATA_FOLDER: path.join(profile, `webview-${randomUUID()}`),
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}`,
    },
  });
  child.on('error', (error) => { logs += error.message; });
  for (const stream of [child.stdout, child.stderr]) {
    stream.on('data', (chunk) => { logs += chunk.toString(); });
  }
  let page;
  const endpoint = `http://127.0.0.1:${port}/json/list`;
  for (let attempt = 0; attempt < 100 && !page; attempt++) {
    const targets = await fetch(endpoint, { signal: AbortSignal.timeout(1000) })
      .then((response) => response.json()).catch(() => []);
    page = targets.find((target) => target.type === 'page' && target.url.includes('tauri.localhost'));
    if (!page) await delay(100);
  }
  assert(page, 'The release WebView did not start');
  socket = new WebSocket(page.webSocketDebuggerUrl);
  await once(socket, 'open', { signal: AbortSignal.timeout(5000) });
  let sequence = 0;
  async function command(method, params) {
    const id = ++sequence;
    socket.send(JSON.stringify({ id, method, params }));
    const signal = AbortSignal.timeout(5000);
    for (;;) {
      const [message] = await once(socket, 'message', { signal });
      const reply = JSON.parse(message.data);
      if (reply.id !== id) continue;
      assert(reply.result && !reply.result.exceptionDetails, `WebView command failed: ${method}`);
      return reply.result;
    }
  }
  async function evaluate(expression) {
    const response = await command('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
    return response.result.value;
  }
  async function pressSpace() {
    const key = { key: ' ', code: 'Space', windowsVirtualKeyCode: 32 };
    await command('Input.dispatchKeyEvent', { ...key, type: 'rawKeyDown' });
    await command('Input.dispatchKeyEvent', { ...key, type: 'keyUp' });
  }
  async function invoke(command, args) {
    const response = await evaluate(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(args ?? {})}).then(value => ({ok:true,value}), error => ({ok:false,error:String(error)}))`);
    assert(markers.every((marker) => !JSON.stringify(response).includes(marker)), 'IPC exposed a synthetic credential');
    return response;
  }
  return { evaluate, invoke, pressSpace };
}

async function stop() {
  socket?.close();
  socket = undefined;
  connection = undefined;
  if (!child || child.exitCode !== null || child.signalCode !== null) return;
  const exited = once(child, 'exit', { signal: AbortSignal.timeout(5000) });
  child.kill();
  await exited;
}

async function waitFor(expression) {
  for (let attempt = 0; attempt < 50; attempt++) {
    if (await connection.evaluate(expression)) return;
    await delay(100);
  }
  assert.fail(`The EXE did not display the expected state: ${expression}`);
}

const bybitDemo = { venue: 'bybit', environment: 'demo' };
const bybitTestnet = { venue: 'bybit', environment: 'testnet' };
const okxDemo = { venue: 'okx', environment: 'demo' };
const routeKey = ({ venue, environment }) => `${venue}/${environment}`;
const credentialArgs = (route) => ({
  ...route, key: markers[0], secret: markers[1], passphrase: route.venue === 'okx' ? markers[2] : null,
});

async function success(command, args) {
  const result = await connection.invoke(command, args);
  assert(result.ok, `${command} failed`);
  return result.value;
}

async function rejected(command, args) {
  assert(!(await connection.invoke(command, args)).ok, `${command} unexpectedly succeeded`);
}

function assertAccount(accounts, route, credentialStatus) {
  const account = accounts.find(({ venue }) => venue === route.venue);
  assert.deepEqual(account, { ...route, credentialStatus, checkStatus: null, checkedAtMs: null });
}

async function save(route) {
  boundRoutes.set(routeKey(route), route);
  assertAccount(await success('save_exchange_credentials', credentialArgs(route)), route, 'configured');
}

async function disconnect(route) {
  assertAccount(await success('disconnect_exchange_account', route), route, 'missing');
  boundRoutes.delete(routeKey(route));
  await rejected('verify_exchange_credentials', route);
}

async function assertPrivateStorage() {
  assert.equal(await readFile(legacyPath, 'utf8'), legacyMarker);
  const files = await readdir(paper);
  assert(files.includes('accounts.sqlite3'));
  for (const name of files.filter((file) => file.startsWith('accounts.sqlite3'))) {
    const bytes = await readFile(path.join(paper, name));
    assert(markers.every((marker) => !bytes.includes(marker)), 'SQLite exposed a synthetic credential');
  }
  assert(markers.every((marker) => !logs.includes(marker)), 'Application output exposed a synthetic credential');
}

try {
  await mkdir(paper);
  await writeFile(legacyPath, legacyMarker);
  connection = await start();
  await waitFor('document.querySelectorAll(".account-card").length === 2 && Boolean(document.querySelector("#opportunities-title"))');
  assert.equal(await connection.evaluate('document.querySelector(".version")?.textContent'), 'v0.5.1');
  assert.equal(await connection.evaluate('document.querySelector("output")?.textContent'), 'Paper');
  assert.deepEqual(await connection.evaluate('Array.from(document.querySelectorAll(".account-card h3"), node => node.textContent)'), ['Bybit', 'OKX']);
  assert(await connection.evaluate('!document.querySelector("#profile-name, .account-card input:not([type=password])")'));
  assert.equal(await connection.evaluate('document.querySelector("#rates-title")?.textContent'), 'Ставки HookScreener');
  assert.match(await connection.evaluate('document.querySelector("#opportunities-title")?.textContent'), /Мои связки\s*·\s*0/u);
  assert(await connection.evaluate('document.querySelector(".opportunities")?.textContent.includes("Для знакомства откройте учебный пример без ключей.")'));
  await connection.evaluate(`(${exampleButton})?.click()`);
  await waitFor('document.querySelector("#trade-calculator")?.textContent.includes("Недостаточно маржи")');
  assert(await connection.evaluate('document.querySelector("#trade-calculator")?.textContent.includes("ETH-USDT-SWAP")'));
  assert.deepEqual(await connection.evaluate(`Array.from([...document.querySelectorAll('#trade-calculator tr')]
    .find(row => row.querySelector('th')?.textContent === 'Объём после округления')
    ?.querySelectorAll('td') ?? [], cell => cell.textContent)`), ['0,05 ETH', '5 контр.']);
  const { snapshotId, legs } = await success('open_trade_calculator', { candidate: null });
  assert.deepEqual(legs.map(({ instrument, fundingRatePct, intervalMinutes }) => [instrument, fundingRatePct, intervalMinutes]),
    [['ETHUSDT', '-0.1', 480], ['ETH-USDT-SWAP', '0.15', 480]]);
  const request = { longBalance: '50', shortBalance: '50', notional: '100', leverage: '5', horizonMinutes: 480 };
  const plan = await success('calculate_trade', { snapshotId, request });
  assert.deepEqual([plan.long.leverage, plan.short.leverage], ['3', '2']);
  assert.deepEqual([plan.long.quantity, plan.short.quantity], ['0.05', '5']);
  assert.deepEqual([plan.residualBase, plan.residualUsdt, plan.residualAboveLimit], ['0', '0', false]);
  assert.deepEqual(plan.short.issues, ['Недостаточно маржи.']);
  assert.equal(plan.short.requiredMargin, '50.0874875');
  assert.equal(plan.feesTotal, '0.199975');
  assert.equal(plan.fundingAfterFees, '0.050025');
  assert.deepEqual(plan.fundingEvents.map(({ side, amount }) => [side, amount]), [['long', '0.1'], ['short', '0.15']]);
  const shortHorizon = await success('calculate_trade', {
    snapshotId, request: { ...request, longBalance: '49', shortBalance: '51', horizonMinutes: 120 },
  });
  assert.deepEqual(shortHorizon.short.issues, []);
  assert.deepEqual(shortHorizon.fundingEvents.map(({ side }) => side), ['long']);
  const rounded = await success('calculate_trade', { snapshotId, request: { ...request, notional: '103' } });
  assert.deepEqual([rounded.residualBase, rounded.residualUsdt, rounded.residualAboveLimit], ['0.001', '2', true]);
  await rejected('calculate_trade', { snapshotId, request: { ...request, horizonMinutes: 0 } });
  const next = await success('open_trade_calculator', { candidate: null });
  assert.notEqual(next.snapshotId, snapshotId);
  await rejected('calculate_trade', { snapshotId, request });
  await rejected('open_trade_calculator', { candidate: {
    longVenue: 'bybit_futures', shortVenue: 'okx_futures', longInstrument: 'ETHUSDT', shortInstrument: 'ETH-USDT-SWAP',
  } });
  assert.equal(await connection.evaluate(`(${filterDetails})?.open`), false);
  assert.equal(await connection.evaluate(`(${accountDetails})?.open`), false);
  assert.equal(await connection.evaluate(`(${connectedOnlyControl})?.checked`), false);
  assert.equal(await connection.evaluate(`(${connectedOnlyControl})?.type`), 'checkbox');
  await connection.evaluate(`(${filterDetails}).querySelector('summary').focus()`);
  assert(await connection.evaluate(`document.activeElement === (${filterDetails}).querySelector('summary')`));
  await connection.pressSpace();
  await waitFor(`(${filterDetails}).open`);
  await connection.evaluate(`(${connectedOnlyControl}).click()`);
  await waitFor(`(${connectedOnlyControl}).checked && !document.querySelector('.rate-group-row')`);
  await connection.pressSpace();
  await waitFor(`!(${filterDetails}).open && (${connectedOnlyControl}).checked`);
  await connection.pressSpace();
  await waitFor(`(${filterDetails}).open && (${connectedOnlyControl}).checked`);
  await connection.evaluate(`[...document.querySelectorAll('button')]
    .find(button => button.textContent.trim() === 'Сбросить фильтры').click()`);
  await waitFor(`!(${connectedOnlyControl}).checked`);
  await connection.evaluate(`(${accountDetails}).querySelector('summary').focus()`);
  await connection.pressSpace();
  await waitFor(`(${accountDetails}).open`);

  assert.deepEqual(await success('exchange_accounts'), []);
  await rejected('profile_name');
  await rejected('save_profile_name', { name: 'QA' });
  await rejected('resolve_exchange_account', { id: 'qa' });
  await rejected('select_exchange_account', { id: 'qa' });
  await rejected('create_exchange_account', { venue: 'okx', environment: 'testnet' });
  assertAccount(await success('create_exchange_account', bybitDemo), bybitDemo, 'missing');
  await rejected('create_exchange_account', bybitDemo);
  await rejected('create_exchange_account', bybitTestnet);
  assertAccount(await success('create_exchange_account', okxDemo), okxDemo, 'missing');
  await rejected('create_exchange_account', okxDemo);
  await rejected('reconfigure_exchange_account', { venue: 'okx', environment: 'testnet' });
  for (const route of [bybitDemo, okxDemo]) {
    await rejected('verify_exchange_credentials', route);
    await save(route);
    assertAccount(await success('verify_exchange_credentials', route), route, 'configured');
  }
  await rejected('reconfigure_exchange_account', bybitTestnet);
  await stop();

  await assertPrivateStorage();
  const database = new DatabaseSync(databasePath, { readOnly: true });
  let references;
  try {
    assert.equal(database.prepare('PRAGMA user_version').get().user_version, 1);
    references = database.prepare('SELECT venue, environment, secret_ref FROM exchange_accounts ORDER BY venue').all();
    assert.deepEqual(references.map(({ venue, environment }) => ({ venue, environment })), [bybitDemo, okxDemo]);
    assert(references.every(({ secret_ref }) => /^[0-9a-f]{32}$/.test(secret_ref)));
    assert.notEqual(references[0].secret_ref, references[1].secret_ref);
  } finally {
    database.close();
  }

  connection = await start();
  await waitFor('document.querySelectorAll(".account-card").length === 2');
  const accounts = await success('exchange_accounts');
  assert.equal(accounts.length, 2);
  assert(references.every(({ secret_ref }) => !JSON.stringify(accounts).includes(secret_ref)));
  for (const route of [bybitDemo, okxDemo]) {
    assertAccount(accounts, route, 'configured');
    assertAccount(await success('verify_exchange_credentials', route), route, 'configured');
    await disconnect(route);
  }
  assertAccount(await success('reconfigure_exchange_account', bybitTestnet), bybitTestnet, 'missing');
  await rejected('verify_exchange_credentials', bybitDemo);
  await rejected('disconnect_exchange_account', bybitDemo);
  boundRoutes.set(routeKey(bybitTestnet), bybitTestnet);
  await rejected('save_exchange_credentials', credentialArgs(bybitDemo));
  await save(bybitTestnet);
  assertAccount(await success('verify_exchange_credentials', bybitTestnet), bybitTestnet, 'configured');
  await disconnect(bybitTestnet);
  await stop();
  await assertPrivateStorage();
  assert(!(await readdir(profile)).includes('hookscreener-quota.sqlite3'));
  console.log('Native Windows Paper calculator, exact margin and funding, keyboard disclosures, filters, accounts, restart, environment isolation and disconnect passed.');
} finally {
  try {
    if (boundRoutes.size) {
      if (!connection || child?.exitCode !== null || child?.signalCode !== null) connection = await start();
      for (const route of boundRoutes.values()) {
        await connection.invoke('disconnect_exchange_account', route);
      }
    }
  } finally {
    await stop();
    const resolvedProfile = await realpath(profile);
    assert.equal(path.dirname(resolvedProfile), temporaryRoot);
    assert(path.basename(resolvedProfile).startsWith('funding-accounts-qa-'));
    await rm(resolvedProfile, { recursive: true, force: true, maxRetries: 8, retryDelay: 200 });
  }
}
