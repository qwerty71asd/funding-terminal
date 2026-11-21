// Windows smoke test for the bundled frontend. Only the Tauri IPC boundary is simulated.
import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { mkdtemp, readFile, readdir, rm } from 'node:fs/promises';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';

// This function runs in the test page before the production bundle loads.
function testPage() {
  let configured = false;
  let attempts = 0;
  let last = null;
  const now = Date.now();
  const snapshot = {
    plan: 'BASIC', delaySeconds: 900, freshnessMs: now - 900000,
    stale: false, rejectedRows: 1, candidateCount: 0,
    rates: [
      { coin: 'QA-BTC', venue: 'bybit_futures', hourlyPct: '-0.00375',
        intervalHours: 8, nextFundingMs: now + 7200000, updatedMs: now - 900000, stale: false },
      { coin: 'QA-BTC', venue: 'okx_futures', hourlyPct: '0.001',
        intervalHours: 4, nextFundingMs: now + 3600000, updatedMs: now - 3600000, stale: true },
    ],
  };
  window.__TAURI_INTERNALS__ = {
    async invoke(command) {
      switch (command) {
        case 'trading_mode': return 'paper';
        case 'profile_name': return 'QA';
        case 'hookscreener_key_configured': return configured;
        case 'funding_snapshot':
          return last && { ...last, stale: Date.now() - now >= 30000 };
        case 'refresh_funding':
          attempts++;
          if (attempts === 1) {
            last = snapshot;
            return snapshot;
          }
          throw 'Учебный отказ источника';
        default: throw Error('Unexpected IPC: ' + command);
      }
    },
  };
  const button = (label) => [...document.querySelectorAll('button')].find(el => el.textContent.trim() === label && !el.disabled);
  const visible = (label) => document.body.innerText.includes(label);
  const waitFor = async (condition, label) => {
    for (let i = 0; i < 200; i++) {
      if (condition()) return;
      await new Promise(resolve => setTimeout(resolve, 20));
    }
    throw Error(label);
  };
  window.addEventListener('load', async () => {
    try {
      await waitFor(() => visible('Ключ не настроен') && button('Проверить ключ'), 'missing-key state');
      if (attempts !== 0 || visible('QA-BTC')) throw Error('unexpected market data on launch');
      configured = true;
      button('Проверить ключ').click();
      await waitFor(() => button('Обновить ставки'), 'rediscover configured key');
      button('Обновить ставки').click();
      await waitFor(() => visible('QA-BTC') && visible('-0,00375') && visible('UTC'), 'rate or UTC missing');
      for (const label of ['%/ч', '0,001', 'Устарела', 'Мои связки · 0']) {
        if (!visible(label)) throw Error('Missing: ' + label);
      }
      await waitFor(() => button('Обновить ставки'), 'manual refresh unavailable');
      button('Обновить ставки').click();
      await waitFor(() => visible('Учебный отказ источника') && visible('Показан предыдущий снимок.'), 'previous-snapshot warning missing');
      if (!visible('QA-BTC') || attempts !== 2) throw Error('last good snapshot or request count changed');
      await new Promise(resolve => setTimeout(resolve, 31000));
      if (!visible('Снимок устарел') || attempts !== 2) throw Error('local freshness update failed');
      document.body.dataset.qaResult = 'pass';
    } catch (error) { document.body.dataset.qaResult = error.message; }
  });
}

const dist = fileURLToPath(new URL('../../apps/desktop/dist/', import.meta.url));
const page = (await readFile(path.join(dist, 'index.html'), 'utf8'))
  .replace('<head>', '<head><script>(' + testPage.toString() + ')()</script>');
const files = new Map([['/', ['text/html; charset=utf-8', page]]]);
for (const name of await readdir(path.join(dist, 'assets'))) {
  const type = name.endsWith('.js') ? 'text/javascript' : 'text/css';
  files.set('/assets/' + name, [type, await readFile(path.join(dist, 'assets', name))]);
}
const server = createServer((request, response) => {
  const resource = files.get(request.url);
  if (!resource) { response.writeHead(404).end(); return; }
  response.writeHead(200, { 'Content-Type': resource[0] }).end(resource[1]);
});
const profile = await mkdtemp(path.join(tmpdir(), 'funding-window-'));
try {
  await new Promise((resolve, reject) => server.once('error', reject).listen(0, '127.0.0.1', resolve));
  const edge = path.join(process.env['ProgramFiles(x86)'], 'Microsoft', 'Edge', 'Application', 'msedge.exe');
  const { stdout } = await promisify(execFile)(edge, [
    '--headless', '--disable-gpu', '--disable-background-networking', '--no-first-run',
    '--user-data-dir=' + profile, '--dump-dom', '--virtual-time-budget=50000',
    'http://127.0.0.1:' + server.address().port + '/',
  ], { windowsHide: true, timeout: 30000 });
  assert.equal(stdout.match(/<body[^>]*data-qa-result="([^"]+)"/)?.[1], 'pass', 'Funding window scenario');
  console.log('PASS: missing key, key recheck, manual refresh, rates, previous snapshot after failed refresh');
} finally {
  server.close();
  if (path.dirname(path.resolve(profile)) === path.resolve(tmpdir()) && path.basename(profile).startsWith('funding-window-')) {
    await rm(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 150 });
  }
}
