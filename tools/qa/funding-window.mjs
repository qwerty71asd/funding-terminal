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
  let keyChecks = 0;
  let attempts = 0;
  let saves = 0;
  const marker = 'qa-' + crypto.randomUUID();
  let last = null;
  const now = Date.now();
  const snapshot = {
    plan: 'BASIC', delaySeconds: 900, freshnessMs: now - 940000, checkedAtMs: now,
    staleReason: null, rejectedRows: 1, candidateCount: 0,
    rates: [
      { coin: 'QA-BTC', venue: 'bybit_futures', hourlyPct: '-0.00375',
        intervalHours: 8, nextFundingMs: now + 7200000, updatedMs: now - 900000,
        staleReason: null },
      { coin: 'QA-BTC', venue: 'okx_futures', hourlyPct: '0.001',
        intervalHours: 4, nextFundingMs: now + 3600000, updatedMs: now - 961000,
        staleReason: 'tooOld' },
      { coin: 'QA-PAST', venue: 'bybit_futures', hourlyPct: '0',
        intervalHours: 8, nextFundingMs: now - 1000, updatedMs: now - 900000,
        staleReason: 'fundingPassed' },
      { coin: 'QA-FUTURE', venue: 'bybit_futures', hourlyPct: '0',
        intervalHours: 8, nextFundingMs: now + 7200000, updatedMs: now + 120000,
        staleReason: 'futureTimestamp' },
    ],
  };
  window.__TAURI_INTERNALS__ = {
    async invoke(command, args) {
      // The desktop command returns on a later task, after the pending state is rendered.
      await new Promise(resolve => setTimeout(resolve, 5));
      switch (command) {
        case 'trading_mode': return 'paper';
        case 'profile_name': return 'QA';
        case 'hookscreener_key_configured':
          keyChecks++;
          return configured;
        case 'save_hookscreener_key': {
          saves++;
          if (args?.key !== marker + saves) throw Error('wrong key passed to the native command');
          if (saves === 1) throw 'Synthetic save failure ' + args.key;
          configured = true;
          return;
        }
        case 'funding_snapshot':
          if (!last || Date.now() - now < 30000) return last;
          return {
            ...last, checkedAtMs: now + 31000, staleReason: 'tooOld',
            rates: last.rates.map(row => row.staleReason ? row : {
              ...row, staleReason: 'snapshotStale',
            }),
          };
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
  const click = (label) => {
    const target = button(label);
    if (!target) throw Error('Button unavailable: ' + label);
    target.click();
  };
  const visible = (label) => document.body.innerText.includes(label);
  const rowText = (label) => [...document.querySelectorAll('tbody tr')]
    .find(row => row.innerText.includes(label))?.innerText ?? '';
  const passwordField = () => document.querySelector('input[type="password"]');
  const enterKey = (value) => {
    const input = passwordField();
    if (!input || input.value) throw Error('expected an empty masked field');
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, value);
    input.dispatchEvent(new Event('input', { bubbles: true }));
  };
  const assertSecretCleared = () => {
    if ([...document.querySelectorAll('input')].some(el => el.value.includes(marker))
      || document.body.innerText.includes(marker) || document.body.innerHTML.includes(marker)
      || [localStorage, sessionStorage].some(store => JSON.stringify(store).includes(marker))) {
      throw Error('secret retained after editing ended');
    }
  };
  const waitFor = async (condition, label) => {
    for (let i = 0; i < 200; i++) {
      if (condition()) return;
      await new Promise(resolve => setTimeout(resolve, 20));
    }
    throw Error(label);
  };
  window.addEventListener('load', async () => {
    try {
      await waitFor(() => visible('Ключ не настроен') && button('Добавить ключ'), 'missing-key state');
      if (attempts !== 0 || visible('QA-BTC')) throw Error('unexpected market data on launch');
      const startupChecks = keyChecks;
      click('Проверить ключ');
      await waitFor(() => keyChecks > startupChecks && button('Добавить ключ'), 'local key recheck unavailable');
      click('Добавить ключ');
      await waitFor(passwordField, 'key form unavailable');
      enterKey(marker + '1');
      await waitFor(() => button('Сохранить ключ'), 'key submit unavailable');
      click('Сохранить ключ');
      await waitFor(() => saves === 1 && visible('Не удалось сохранить ключ'), 'storage failure not reported');
      if (configured || button('Обновить ставки')) throw Error('failed save enabled refresh');
      assertSecretCleared();
      enterKey(marker + '2');
      await waitFor(() => button('Сохранить ключ'), 'retry unavailable');
      click('Сохранить ключ');
      await waitFor(() => visible('Ключ сохранён.') && button('Заменить ключ') && button('Обновить ставки'), 'saved key not recognized');
      assertSecretCleared();
      click('Заменить ключ');
      await waitFor(passwordField, 'replacement form unavailable');
      enterKey(marker + '-cancel');
      click('Отмена');
      await waitFor(() => !passwordField(), 'cancel kept form open');
      if (saves !== 2 || !configured) throw Error('cancel changed saved key');
      assertSecretCleared();
      click('Заменить ключ');
      await waitFor(passwordField, 'replacement form unavailable after cancel');
      enterKey(marker + '3');
      await waitFor(() => button('Сохранить ключ'), 'replacement submit unavailable');
      click('Сохранить ключ');
      await waitFor(() => !passwordField() && saves === 3 && button('Обновить ставки'), 'replacement did not finish');
      assertSecretCleared();
      if (attempts !== 0) throw Error('credential editing consumed a provider request');
      click('Обновить ставки');
      await waitFor(() => visible('QA-BTC') && visible('-0,00375') && visible('UTC'), 'rate or UTC missing');
      for (const label of ['%/ч', '0,001', 'Мои связки · 0', 'Снимок актуален с учётом задержки',
        'Задержка источника: 15 мин 0 с', 'Порог предупреждения: 16 мин 0 с']) {
        if (!visible(label)) throw Error('Missing: ' + label);
      }
      if (!rowText('OKX').includes('Строка старше порога') || !rowText('OKX').includes('16 мин 1 с')) {
        throw Error('The row just past the threshold needs a reason and an exact age');
      }
      if (!rowText('QA-PAST').includes('Время ближайшей выплаты уже прошло')
        || !rowText('QA-FUTURE').includes('Время строки позже проверки')) {
        throw Error('Distinct row reasons missing');
      }
      await waitFor(() => button('Обновить ставки'), 'manual refresh unavailable');
      click('Обновить ставки');
      await waitFor(() => visible('Учебный отказ источника') && visible('Показан предыдущий снимок.'), 'previous-snapshot warning missing');
      if (!visible('QA-BTC') || attempts !== 2) throw Error('last good snapshot or request count changed');
      await new Promise(resolve => setTimeout(resolve, 31000));
      if (!visible('Снимок старше порога') || !rowText('-0,00375').includes('Снимок устарел')
        || !rowText('-0,00375').includes('15 мин 31 с') || attempts !== 2) {
        throw Error('local freshness update failed');
      }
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
  const browserArgs = [
    '--headless', '--disable-gpu', '--disable-background-networking', '--no-first-run',
    '--dump-dom', '--virtual-time-budget=50000',
    'http://127.0.0.1:' + server.address().port + '/',
  ];
  const browserOptions = { windowsHide: true, timeout: 30000 };
  const run = promisify(execFile);
  const edge = path.join(process.env['ProgramFiles(x86)'], 'Microsoft', 'Edge', 'Application', 'msedge.exe');
  const launch = (exe, name) => run(exe, ['--user-data-dir=' + path.join(profile, name), ...browserArgs], browserOptions);
  let { stdout } = await launch(edge, 'edge');
  // Some Edge installations exit without a DOM. Chrome supports the same headless flags.
  if (!stdout.trim()) {
    const chrome = path.join(process.env.ProgramFiles, 'Google', 'Chrome', 'Application', 'chrome.exe');
    ({ stdout } = await launch(chrome, 'chrome'));
    console.log('Browser: Chrome');
  } else {
    console.log('Browser: Edge');
  }
  assert.equal(stdout.match(/<body[^>]*data-qa-result="([^"]+)"/)?.[1], 'pass', 'Funding window scenario');
  console.log('PASS: credential form, manual refresh, age and threshold, row reasons, stale snapshot, previous snapshot after failed refresh');
} finally {
  server.close();
  if (path.dirname(path.resolve(profile)) === path.resolve(tmpdir()) && path.basename(profile).startsWith('funding-window-')) {
    await rm(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 150 });
  }
}
