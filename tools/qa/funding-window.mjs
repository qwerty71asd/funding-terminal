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
  const preview = new URLSearchParams(location.search).get('preview');
  let configured = false;
  let keyChecks = 0;
  let attempts = 0;
  let saves = 0;
  const marker = 'qa-' + crypto.randomUUID();
  let last = null;
  const accounts = [];
  let accountLoads = 0;
  let accountChecks = 0;
  let accountSaves = 0;
  let storageChecks = 0;
  let restoreStorageAccess = null;
  const unexpectedCommands = [];
  let catalogCalls = 0;
  let catalogReady = false;
  let tradeChecks = 0;
  let tradeCalculations = 0;
  let marketTradeChecks = 0;
  let latestTrade = null;
  const now = Date.now();
  const utcMidnight = new Date(now);
  utcMidnight.setUTCHours(24, 0, 0, 0);
  const minuteMs = 60_000;
  const longFundingMs = +utcMidnight + minuteMs;
  const shortFundingMs = +utcMidnight - minuteMs;
  const rate = (coin, venue, hourlyPct, intervalPct, eightHourPct, overrides = {}) => ({
    coin, venue, hourlyPct, intervalPct, eightHourPct,
    intervalHours: 8, nextFundingMs: now + 7200000, updatedMs: now - 900000,
    staleReason: null, ...overrides,
  });
  const snapshot = {
    plan: 'BASIC', delaySeconds: 900, freshnessMs: now - 940000, checkedAtMs: now,
    staleReason: null, rejectedRows: 1, catalogReady: false, catalogIncomplete: false, candidates: [],
    rateGroups: [
      { coin: 'QA-BTC', spreadEightHoursPct: '0.05', rates: [
        rate('QA-BTC', 'bybit_futures', '-0.00375', '-0.03', '-0.03', {
          nextFundingMs: longFundingMs,
        }),
        rate('QA-BTC', 'okx_futures', '0.001', '0.004', '0.008', {
          intervalHours: 4, nextFundingMs: shortFundingMs, updatedMs: now - 961000, staleReason: 'tooOld',
        }),
        rate('QA-BTC', 'binance_futures', '0.0025', '0.02', '0.02', {
          nextFundingMs: longFundingMs + minuteMs,
        }),
      ] },
      { coin: 'QA-EQUAL', spreadEightHoursPct: '0', rates: [
        rate('QA-EQUAL', 'bybit_futures', '0.001', '0.008', '0.008'),
        rate('QA-EQUAL', 'okx_futures', '0.001', '0.008', '0.008'),
      ] },
      { coin: 'QA-ETH', spreadEightHoursPct: '0.21', rates: [
        rate('QA-ETH', 'okx', '-0.0125', '-0.1', '-0.1'),
        rate('QA-ETH', 'gate_futures', '0.01375', '0.11', '0.11'),
      ] },
      { coin: 'QA-FUTURE', spreadEightHoursPct: null, rates: [
        rate('QA-FUTURE', 'bybit', '0', '0', '0', {
          updatedMs: now + 120000, staleReason: 'futureTimestamp',
        }),
      ] },
      { coin: 'QA-PAST', spreadEightHoursPct: null, rates: [
        rate('QA-PAST', 'bybit_futures', '0', '0', '0', {
          nextFundingMs: now - 1000, staleReason: 'fundingPassed',
        }),
      ] },
      { coin: 'QA-SOL', spreadEightHoursPct: '0.1', rates: [
        rate('QA-SOL', 'binance_futures', '0.0025', '0.01', '0.02', { intervalHours: 4 }),
        rate('QA-SOL', 'bybit_futures', '0.015', '0.12', '0.12'),
      ] },
      { coin: 'QA-ZNEAR', spreadEightHoursPct: '0.0039999999999999999999999992', rates: [
        rate('QA-ZNEAR', 'binance_futures', '0.0025000000000000000000000001',
          '0.0200000000000000000000000008', '0.0200000000000000000000000008'),
        rate('QA-ZNEAR', 'bybit_futures', '0.003', '0.024', '0.024'),
      ] },
      ...Array.from({ length: 36 }, (_, index) => {
        const coin = 'QA-MARKET-' + (index + 1);
        return { coin, spreadEightHoursPct: null, rates: [rate(coin, 'binance_futures', '0', '0', '0')] };
      }),
    ],
  };
  const copyAccounts = () => accounts.map(account => ({ ...account }));
  const linkedVenues = () => new Set(accounts.filter(account => account.credentialStatus === 'configured')
    .map(account => account.venue));
  const projectedSnapshot = () => last && ({
    ...last,
    catalogReady,
    catalogIncomplete: catalogReady,
    candidates: catalogReady && linkedVenues().size === 2 ? [{
      coin: 'QA-BTC', longVenue: 'bybit_futures', shortVenue: 'okx_futures',
      longInstrument: 'BTCUSDT', shortInstrument: 'BTC-USDT-SWAP',
      longHourlyPct: '-0.00375', shortHourlyPct: '0.001',
      longFundingMs, shortFundingMs,
      spreadHourlyPct: '0.00475', stale: true,
    }] : [],
  });
  if (preview) {
    configured = true;
    last = snapshot;
    catalogReady = true;
    accounts.push(
      { venue: 'bybit', environment: 'demo', credentialStatus: 'configured', checkStatus: null, checkedAtMs: null },
      { venue: 'okx', environment: 'demo', credentialStatus: 'configured', checkStatus: null, checkedAtMs: null },
    );
  }
  const accountFor = venue => {
    const account = accounts.find(account => account.venue === venue);
    if (!account) throw Error('exchange not propagated through IPC');
    return account;
  };
  const accountForRoute = ({ venue, environment }) => {
    const account = accountFor(venue);
    if (account.environment !== environment) throw Error('stale environment');
    return account;
  };
  const checkTrade = candidate => {
    const example = candidate === null;
    if (!example) {
      const expected = projectedSnapshot().candidates[0];
      for (const field of ['longVenue', 'longInstrument', 'shortVenue', 'shortInstrument']) {
        if (!expected || expected[field] !== candidate[field]) throw Error(`Candidate ${field} did not reach IPC`);
      }
      marketTradeChecks++;
    }
    const checkedAtMs = Date.now();
    const legs = ['bybit', 'okx'].map((venue, index) => ({
      venue,
      instrument: example ? ['ETHUSDT', 'ETH-USDT-SWAP'][index] : ['BTCUSDT', 'BTC-USDT-SWAP'][index],
      source: example ? 'Учебный снимок' : ['api.bybit.com', 'www.okx.com'][index],
      checkedAtMs,
      fundingObservedAtMs: checkedAtMs,
      bookObservedAtMs: checkedAtMs,
      expiresAtMs: example ? null : checkedAtMs + [500, 1400][index],
      fundingRatePct: ['-0.1', '0.15'][index],
      intervalMinutes: 480,
      nextFundingMs: checkedAtMs + [120, 360][index] * minuteMs,
      accountAvailableUsdt: null,
      accountMaxLeverage: example || index === 1 ? ['3', '2'][index] : null,
      accountEnvironment: example ? null : 'demo',
      accountLeverageSource: null,
      accountWarning: !example && index === 0 ? 'Нет данных о комиссии аккаунта.' : null,
      takerFeePct: example || index === 1 ? '0.05' : null,
      error: !example && marketTradeChecks === 1 && index === 1 ? 'Биржа не ответила.' : null,
    }));
    latestTrade = { snapshotId: ++tradeChecks, example, legs };
    return latestTrade;
  };
  const calculateTrade = ({ snapshotId, request }) => {
    if (latestTrade.snapshotId !== snapshotId || latestTrade.legs.some(leg => leg.error)
      || (!latestTrade.example && request.longFeePct !== '0.05')) {
      throw Error('Calculator used unavailable sources or lost a Paper assumption');
    }
    tradeCalculations++;
    const leg = (budget, leverage, requiredMargin, basePerContract, quantity, notional) => ({
      quantity, baseQuantity: '0.05', leverage, availableMargin: budget,
      quantityStep: '0.01', basePerContract, minQuantity: '0.01', minNotional: '1', priceTick: '0.01',
      takerFeePct: '0.05',
      entry: { averagePrice: '2000', notional, fee: '0.05', impactPct: '0' },
      exit: { averagePrice: '2000', notional, fee: '0.05', impactPct: '0' },
      initialMargin: leverage === '3' ? '33.3333' : '49.9875', requiredMargin,
      issues: Number(budget) < Number(requiredMargin) ? ['Недостаточно маржи.'] : [],
    });
    const fundingEvents = latestTrade.legs.map((source, index) => ({
      side: ['long', 'short'][index], atMs: source.nextFundingMs, amount: ['0.1', '0.15'][index],
    })).filter((event, index) => request.horizonMinutes >= [120, 360][index]);
    return {
      long: leg(request.longBalance, '3', '33.4333', '1', '0.05', '100'),
      short: leg(request.shortBalance, '2', '50.0874875', '0.01', '5', '99.975'),
      residualBase: '0', residualUsdt: '0', referencePrice: '2000', residualAboveLimit: false,
      fundingEvents, fundingTotal: ['0', '0.1', '0.25'][fundingEvents.length], feesTotal: '0.2',
      fundingAfterFees: ['-0.2', '-0.1', '0.05'][fundingEvents.length],
    };
  };
  window.__TAURI_INTERNALS__ = {
    async invoke(command, args) {
      // The desktop command returns on a later task, after the pending state is rendered.
      await new Promise(resolve => setTimeout(resolve, 5));
      if (args && ('id' in args || 'name' in args)) {
        unexpectedCommands.push(command);
        throw Error('unexpected identifier in account IPC');
      }
      switch (command) {
        case 'trading_mode': return 'paper';
        case 'exchange_accounts':
          accountLoads++;
          if (!preview && accountLoads === 1) throw 'Не удалось открыть локальное хранилище. Проверьте доступ к папке приложения.';
          if (restoreStorageAccess !== null && accountLoads > restoreStorageAccess) {
            accountFor('bybit').credentialStatus = 'configured';
            restoreStorageAccess = null;
          }
          return copyAccounts();
        case 'create_exchange_account': {
          if (!['bybit', 'okx'].includes(args?.venue) || !['demo', 'testnet'].includes(args.environment)
            || accounts.some(account => account.venue === args.venue)
            || (args.environment === 'testnet' && args.venue !== 'bybit')) {
            throw Error('invalid account entered');
          }
          accounts.push({ ...args, credentialStatus: 'missing',
            checkStatus: null, checkedAtMs: null });
          return copyAccounts();
        }
        case 'reconfigure_exchange_account': {
          const account = accountFor(args.venue);
          if (account.venue !== 'bybit' || account.credentialStatus !== 'missing') throw Error('account cannot change environment');
          account.environment = args.environment;
          return copyAccounts();
        }
        case 'save_exchange_credentials': {
          const account = accountForRoute(args);
          accountSaves++;
          if (args.key !== marker + '-key' || args.secret !== marker + '-secret'
            || args.passphrase !== (account.venue === 'okx' ? marker + '-pass' : null)) {
            throw Error('wrong credentials passed to native command');
          }
          if (accountSaves === 1) throw 'Synthetic credential write failure ' + args.secret;
          if (accountSaves === 3) {
            account.checkStatus = null;
            account.checkedAtMs = null;
            throw 'Synthetic replacement failure ' + args.secret;
          }
          account.credentialStatus = 'configured';
          account.checkStatus = null;
          account.checkedAtMs = null;
          return copyAccounts();
        }
        case 'verify_exchange_credentials': {
          storageChecks++;
          const account = accountForRoute(args);
          if (account.credentialStatus !== 'configured') throw Error('asked to inspect missing credentials');
          if (storageChecks === 2) {
            account.credentialStatus = 'unavailable';
            restoreStorageAccess = accountLoads + 1;
            throw 'Synthetic local read failure ' + marker;
          }
          return copyAccounts();
        }
        case 'check_exchange_account': {
          accountChecks++;
          const account = accountForRoute(args);
          if (account.credentialStatus !== 'configured') throw Error('asked to check unlinked profile');
          account.checkStatus = account.venue === 'okx'
            ? 'restricted' : accountChecks === 1 ? 'connected' : 'rejected';
          account.checkedAtMs = now;
          return copyAccounts();
        }
        case 'disconnect_exchange_account': {
          const account = accountForRoute(args);
          account.credentialStatus = 'missing';
          account.checkStatus = null;
          account.checkedAtMs = null;
          return copyAccounts();
        }
        case 'refresh_exchange_catalog':
          catalogCalls++;
          if (linkedVenues().size !== 2) throw Error('catalog refresh with missing venue');
          if (catalogCalls === 2) throw 'Учебный отказ каталога';
          catalogReady = true;
          return projectedSnapshot();
        case 'open_trade_calculator': return checkTrade(args.candidate);
        case 'calculate_trade': return calculateTrade(args);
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
          if (!last || Date.now() - now < 30000) return projectedSnapshot();
          return {
            ...projectedSnapshot(), checkedAtMs: now + 31000, staleReason: 'tooOld',
            rateGroups: last.rateGroups.map(group => ({
              ...group,
              rates: group.rates.map(row => row.staleReason ? row : { ...row, staleReason: 'snapshotStale' }),
            })),
          };
        case 'refresh_funding':
          attempts++;
          if (attempts === 1) {
            last = snapshot;
            return snapshot;
          }
          throw 'Учебный отказ источника';
        default:
          unexpectedCommands.push(command);
          throw Error('Unexpected IPC: ' + command);
      }
    },
  };
  const card = venue => document.querySelector(`section[aria-labelledby="${venue}-account-title"]`);
  const button = (label, scope = document) => [...scope.querySelectorAll('button')]
    .find(el => el.textContent.trim() === label && !el.disabled);
  const click = (label, scope = document) => {
    const target = button(label, scope);
    if (!target) throw Error('Button unavailable: ' + label);
    target.click();
  };
  const visible = (label) => document.body.innerText.includes(label);
  const panelText = selector => document.querySelector(selector)?.innerText.replace(/\s+/g, ' ').trim() ?? '';
  const usesAbbreviatedPercentagePoints = text => /п\.\s*п\./iu.test(text);
  const groupRow = coin => document.querySelector(`.rate-group-row[data-coin="${coin}"]`);
  const groupOrder = () => [...document.querySelectorAll('.rate-group-row')]
    .map(row => row.dataset.coin);
  const detailRow = coin => groupRow(coin)?.nextElementSibling?.matches('.rate-detail-row:not([hidden])')
    ? groupRow(coin).nextElementSibling : null;
  const rateDetail = (coin, venue) => detailRow(coin)?.querySelector(`.rate-venue-row[data-venue="${venue}"]`);
  const sortButton = name => [...document.querySelectorAll('th button')]
    .find(control => control.getAttribute('aria-label') === name || control.textContent.trim() === name);
  const passwordField = () => document.querySelector('input[type="password"]');
  const setValue = (field, value, action = 'input') => {
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(field), 'value').set.call(field, value);
    field.dispatchEvent(new Event(action, { bubbles: true }));
  };
  const filterLabels = {
    connected: 'Только подключённые биржи',
    coins: 'Монеты',
    rateFrom: 'Ставка от, % за час',
    rateTo: 'Ставка до, % за час',
    payoutFrom: 'Выплата от, UTC',
    payoutTo: 'Выплата до, UTC',
  };
  const filterInput = field => {
    const label = [...document.querySelectorAll('label')]
      .find(node => node.textContent.trim().replace(/\s+/g, ' ') === filterLabels[field]);
    if (!(label?.control instanceof HTMLInputElement)) {
      throw Error(`No labelled filter input for ${filterLabels[field]}`);
    }
    return label.control;
  };
  const setFilter = async (field, value) => {
    setValue(filterInput(field), value);
    await new Promise(resolve => setTimeout(resolve, 0));
  };
  const resetFilters = () => click('Сбросить фильтры');
  const utcMinute = ms => new Date(ms).toISOString().slice(0, 16);
  const shownCandidates = () => document.querySelectorAll('.candidate-table tbody tr').length;
  const shownVenues = coin => [...(detailRow(coin)?.querySelectorAll('.rate-venue-row') ?? [])]
    .map(row => row.dataset.venue).join(',');
  const accountsSettings = () => document.querySelector('details#exchange-settings');
  const filterSettings = () => document.querySelector('details#market-filter-settings');
  const comparisonHelp = () => document.querySelector('details.rate-method');
  const summary = details => details?.querySelector(':scope > summary');
  const filterCount = () => Number(filterSettings()?.querySelector('.filter-count')?.textContent ?? 0);
  const enterKey = (value) => {
    const input = passwordField();
    if (!input || input.value) throw Error('expected an empty masked field');
    setValue(input, value);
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
  const calculator = () => document.querySelector('#trade-calculator');
  const tradeInput = label => [...calculator().querySelectorAll('label')]
    .find(node => node.textContent.trim().replace(/\s+/g, ' ') === label)?.control;
  const payoutRows = () => [...(calculator()?.querySelectorAll('table') ?? [])]
    .find(table => table.caption?.textContent.startsWith('Расчётные выплаты'))?.tBodies[0]?.rows;
  async function checkExample() {
    click('Учебный пример 100 USDT');
    await waitFor(() => payoutRows()?.length === 2, 'Example did not show both payments');
    const text = panelText('#trade-calculator');
    for (const label of ['Учебный снимок', '100 USDT', 'Ставка за период', '0,15 % за 480 мин',
      'Проверено', 'Недостаточно маржи.', '50,0874875 USDT', 'Эффективное плечо', '2 ×',
      '5 контр.', 'Остаточная экспозиция', '0 ETH (0 USDT)', 'Итог учитывает только выплаты и комиссии.']) {
      if (!text.includes(label)) throw Error('Example does not show ' + label);
    }
    const resultRow = (label) => [...calculator().querySelectorAll('tr')]
      .find(row => row.querySelector('th[scope="row"]')?.textContent === label);
    const quantities = (label) => [...resultRow(label).querySelectorAll('td')]
      .map(cell => cell.textContent).join(' / ');
    if (quantities('Объём после округления') !== '0,05 ETH / 5 контр.'
      || quantities('Шаг объёма') !== '0,01 ETH / 0,01 контр.'
      || quantities('Минимальный объём') !== '0,01 ETH / 0,01 контр.') {
      throw Error('Bybit quantity, step and minimum must use the base asset, and OKX must use contracts');
    }
    setValue(tradeInput('Остаток Paper Bybit, USDT'), '49');
    setValue(tradeInput('Остаток Paper OKX, USDT'), '51');
    setValue(tradeInput('Горизонт выплат, мин'), '180');
    await waitFor(() => !payoutRows(), 'Outdated form result remained after changing inputs');
    click('Пересчитать', calculator());
    await waitFor(() => payoutRows()?.length === 1 && payoutRows()[0].innerText.includes('Bybit'),
      'Horizon did not update the displayed payout rows');
    if (visible('Недостаточно маржи.') || tradeChecks !== 1 || attempts !== 0) {
      throw Error('Changing balances should clear deficit without refreshing sources');
    }
    click('Закрыть расчёт', calculator());
    await waitFor(() => !calculator() && document.activeElement === button('Учебный пример 100 USDT'),
      'Closing the example should restore focus');
  }
  async function checkMarketTrade() {
    click('Рассчитать');
    await waitFor(() => visible('Обновите данные OKX.'), 'Exchange failure did not identify the failed leg');
    if (visible('Обновите данные Bybit.') || tradeCalculations !== 2 || shownCandidates() !== 1) {
      throw Error('Partial exchange failure affected a fresh leg, calculated a plan or removed the candidate');
    }
    click('Перепроверить обе ноги', calculator());
    await waitFor(() => marketTradeChecks === 2 && tradeInput('Комиссия тейкера Bybit, % за операцию')
      && visible('api.bybit.com') && visible('www.okx.com') && !visible('Обновите данные OKX.'),
    'Direct source or Paper fee assumption is missing');
    if (payoutRows()) throw Error('Calculator used an unknown fee');
    setValue(tradeInput('Комиссия тейкера Bybit, % за операцию'), '0,05');
    click('Пересчитать', calculator());
    await waitFor(() => payoutRows()?.length === 2, 'Direct calculation did not show payments');
    await waitFor(() => visible('Обновите данные Bybit.') && visible('Предыдущий расчёт · данные устарели.'),
      'Previously calculated values did not show a stale warning');
    if (visible('Обновите данные OKX.') || shownCandidates() !== 1) throw Error('Expired the wrong leg or removed the candidate');
    await waitFor(() => visible('Обновите данные OKX.'), 'Second leg expiry was not shown');
    click('Перепроверить и пересчитать', calculator());
    await waitFor(() => payoutRows()?.length === 2 && marketTradeChecks === 3 && !visible('Обновите данные Bybit.'),
      'Refreshing a stale estimate lost submitted parameters');
    click('Закрыть расчёт', calculator());
    await waitFor(() => !calculator() && shownCandidates() === 1, 'Closing calculator lost the current candidate');
  }
  async function setDisclosure(details, open) {
    const trigger = summary(details);
    if (!trigger) throw Error('Missing disclosure control');
    if (details.open === open) return;
    trigger.click();
    await waitFor(() => details.open === open, 'Disclosure did not change: ' + trigger.textContent.trim());
  }
  function checkCompactOverview() {
    window.scrollTo({ top: 0, behavior: 'instant' });
    const opportunities = document.querySelector('.opportunities');
    const overview = document.querySelector('.rate-overview');
    const heading = document.querySelector('#opportunities-title')?.getBoundingClientRect();
    const candidate = opportunities?.querySelector('tbody tr')?.getBoundingClientRect();
    const calcButton = button('Рассчитать', opportunities)?.getBoundingClientRect();
    if (accountsSettings()?.open || filterSettings()?.open || comparisonHelp()?.open
      || groupOrder().length !== snapshot.rateGroups.length
      || !(opportunities?.compareDocumentPosition(overview) & Node.DOCUMENT_POSITION_FOLLOWING)
      || !heading || heading.top < 0 || heading.bottom > innerHeight
      || !candidate || candidate.top < 0 || candidate.bottom > innerHeight
      || !calcButton || calcButton.right > innerWidth) {
      throw Error(`Candidate not fully visible above a long overview at ${innerWidth} × ${innerHeight} (${Math.round(heading?.top)}, ${Math.round(candidate?.top)}…${Math.round(candidate?.bottom)}; ${groupOrder().length} groups)`);
    }
    if (document.documentElement.scrollWidth > innerWidth) {
      throw Error(`Main page overflows horizontally at ${innerWidth} × ${innerHeight}`);
    }
    document.body.dataset.qaViewport = `${innerWidth}×${innerHeight}`;
  }
  async function sortRates(name, direction, expected, subset = expected) {
    const control = sortButton(name);
    if (!control) throw Error('Rate sort unavailable: ' + name);
    control.click();
    await waitFor(() => sortButton(name)?.closest('th')?.getAttribute('aria-sort') === direction,
      `${name} did not report its ${direction} order`);
    const order = groupOrder().filter(coin => subset.includes(coin));
    if (order.join(',') !== expected.join(',')) {
      throw Error(`${name} ${direction} sorted ${order.join(',')} instead of ${expected.join(',')}`);
    }
  }
  async function showDetails(coin) {
    if (!detailRow(coin)) {
      const control = groupRow(coin)?.querySelector('button[aria-expanded]');
      if (!control || control.getAttribute('aria-expanded') !== 'false') {
        throw Error('Collapsed venue details unavailable for ' + coin);
      }
      control.click();
    }
    await waitFor(() => detailRow(coin) && groupRow(coin)
      .querySelector('button[aria-expanded="true"]'), 'Venue details did not expand for ' + coin);
    return detailRow(coin);
  }
  async function checkRateGroups() {
    const overview = document.querySelector('.overview');
    if (!overview.innerText.includes('Показано монет: 43 из 43')
      || !overview.innerText.includes('BASIC охватывает до 50 крупнейших монет')) {
      throw Error('Overview must identify the source coverage and count');
    }
    if (comparisonHelp()?.open !== false) throw Error('Rate methodology is open by default');
    await setDisclosure(comparisonHelp(), true);
    const explanation = panelText('.rate-method');
    if (!/Long.+самую низкую ставку за 8 часов.+Short.+самую высокую/iu.test(explanation)
      || !/умножаем каждую часовую ставку на 8 и вычитаем меньшую из большей/iu.test(explanation)
      || !/процентные пункты.+единица разницы между процентами/iu.test(explanation)
      || !/разница между [−-]0,03\s*% и \+0,02\s*% составляет 0,05 процентного пункта/iu.test(explanation)) {
      throw Error('The eight-hour comparison needs its formula, unit and a signed example in the market panel');
    }
    const gapHeading = sortButton('Разница за 8 ч')?.closest('th')?.innerText;
    if (!gapHeading?.includes('процентные пункты') || usesAbbreviatedPercentagePoints(explanation)) {
      throw Error('The market spread needs full percentage-point units');
    }
    for (const side of ['Long', 'Short']) {
      if (!/проценты за 8 часов/iu.test(sortButton(side)?.closest('th')?.innerText ?? '')) {
        throw Error(`${side} lacks its unit or common interval`);
      }
    }
    if (!/каждая точка на шкале.+одна площадка/iu.test(explanation)
      || !/края диапазона показывают самую низкую и самую высокую ставки за час/iu.test(explanation)
      || !/фактические выплаты зависят от интервала и времени расчёта/iu.test(explanation)) {
      throw Error('The range needs to explain its markers, hourly endpoints and actual payout timing');
    }
    const coins = ['QA-BTC', 'QA-EQUAL', 'QA-ETH', 'QA-FUTURE', 'QA-PAST', 'QA-SOL', 'QA-ZNEAR'];
    if (groupOrder().filter(coin => coins.includes(coin)).join(',') !== coins.join(',')
      || sortButton('Монета')?.closest('th')?.getAttribute('aria-sort') !== 'ascending') {
      throw Error('Expected one collapsed row per coin in alphabetical order');
    }
    const btc = groupRow('QA-BTC');
    const [, long, short, spread] = btc.cells;
    if (!long.innerText.includes('Bybit') || !long.innerText.includes('-0,03')
      || !short.innerText.includes('Binance') || !short.innerText.includes('0,02')
      || !spread.innerText.includes('0,05')) {
      throw Error('BTC did not show the signed eight-hour extremes and their spread');
    }
    const range = btc.querySelector('.rate-range');
    const dots = [...(range?.querySelectorAll('.rate-range-dot') ?? [])];
    const [left, middle, right] = dots.map(dot => dot.getBoundingClientRect().left);
    if (dots.map(dot => dot.style.left).join(',') !== '0%,76%,100%'
      || dots[1].dataset.stale !== 'true'
      || !(left < middle && middle < right)
      || Math.abs((middle - left) / (right - left) - 0.76) > 0.02
      || !range.innerText.includes('-0,00375') || !range.innerText.includes('0,0025')) {
      throw Error('BTC range lacks an hourly bound or a venue marker');
    }
    for (const [index, venue, hourly] of [[0, 'Bybit', '-0,00375'], [1, 'OKX', '0,001'], [2, 'Binance', '0,0025']]) {
      const marker = dots[index].title.replace('−', '-');
      if (![venue, 'ставка за час', `${hourly}%`].every(part => marker.includes(part))) {
        throw Error('A range marker has no recognizable venue and hourly rate');
      }
    }
    if (detailRow('QA-BTC') || !btc.innerText.includes('Все биржи (3)')) {
      throw Error('BTC detail should start collapsed and show the venue count');
    }
    const finiteSides = ['QA-BTC', 'QA-ETH', 'QA-SOL', 'QA-ZNEAR'];
    await sortRates('Long', 'descending', ['QA-ZNEAR', 'QA-SOL', 'QA-BTC', 'QA-ETH'], finiteSides);
    await sortRates('Long', 'ascending', ['QA-ETH', 'QA-BTC', 'QA-SOL', 'QA-ZNEAR'], finiteSides);
    await sortRates('Short', 'descending', ['QA-SOL', 'QA-ETH', 'QA-ZNEAR', 'QA-BTC'], finiteSides);
    await sortRates('Short', 'ascending', ['QA-BTC', 'QA-ZNEAR', 'QA-ETH', 'QA-SOL'], finiteSides);
    const finiteSpreads = [...finiteSides, 'QA-EQUAL'];
    await sortRates('Разница за 8 ч', 'descending', ['QA-ETH', 'QA-SOL', 'QA-BTC', 'QA-ZNEAR', 'QA-EQUAL'], finiteSpreads);
    await sortRates('Разница за 8 ч', 'ascending', ['QA-EQUAL', 'QA-ZNEAR', 'QA-BTC', 'QA-SOL', 'QA-ETH'], finiteSpreads);
    await sortRates('Монета', 'ascending', coins);
    await sortRates('Монета', 'descending', [...coins].reverse());
    const equal = groupRow('QA-EQUAL');
    const past = groupRow('QA-PAST');
    if (!equal.cells[3].innerText.includes('0') || !equal.cells[3].innerText.includes('Ставки равны')
      || past.cells[3].innerText.includes('0') || !past.cells[3].innerText.includes('Одна площадка')
      || [equal.cells[1], equal.cells[2], past.cells[1], past.cells[2]]
        .some(cell => !cell.textContent.includes('Нет стороны для сравнения'))) {
      throw Error('Equal rates and a single venue must have different spread states');
    }
    const equalDots = [...equal.querySelectorAll('.rate-range-dot')];
    if (equalDots.map(dot => dot.style.left).join(',') !== '50%,50%'
      || new Set(equalDots.map(dot => dot.getBoundingClientRect().top)).size !== 2) {
      throw Error('Equal-rate markers overlap or imply a spread');
    }

    const details = await showDetails('QA-BTC');
    const displayedVenues = [...details.querySelectorAll('.rate-venue-row')]
      .map(row => row.dataset.venue);
    if (displayedVenues.join(',') !== 'bybit_futures,okx_futures,binance_futures') {
      throw Error('Expanded BTC did not list every venue in signed hourly order');
    }
    const okxRate = rateDetail('QA-BTC', 'okx_futures').innerText;
    const payout = new Intl.DateTimeFormat('ru-RU', {
      timeZone: 'UTC', dateStyle: 'short', timeStyle: 'medium',
    }).format(shortFundingMs);
    if (!['0,001', '0,004', '0,008', '4 ч', payout, '16 мин 1 с', 'Строка старше порога']
      .every(value => okxRate.includes(value))) {
      throw Error('Expanded OKX lacks the hourly, actual or eight-hour rate, or precise freshness');
    }
    groupRow('QA-BTC').querySelector('button[aria-expanded="true"]').click();
    await waitFor(() => !detailRow('QA-BTC'), 'Venue details did not collapse');
    await showDetails('QA-PAST');
    if (!rateDetail('QA-PAST', 'bybit_futures').innerText.includes('Время ближайшей выплаты уже прошло')) {
      throw Error('Missing elapsed payout explanation');
    }
    await showDetails('QA-FUTURE');
    if (!rateDetail('QA-FUTURE', 'bybit').innerText.includes('Время строки позже проверки')) {
      throw Error('Missing future timestamp explanation');
    }
    await showDetails('QA-BTC');
    if (attempts !== 1 || catalogCalls !== 0 || accountChecks !== 0) {
      throw Error('Sorting or expanding rates sent a request');
    }
    await setDisclosure(comparisonHelp(), false);
  }
  async function checkFiltersWithBothAccounts() {
    const requestsBefore = [attempts, catalogCalls, accountChecks, accountLoads, keyChecks];
    const hasBTCAndCandidate = () => groupRow('QA-BTC') && shownCandidates() === 1;
    filterInput('connected').click();
    await showDetails('QA-BTC');
    await waitFor(() => shownVenues('QA-BTC') === 'bybit_futures,okx_futures'
      && shownCandidates() === 1, 'Only linked exchanges should remain with both accounts');
    const btc = groupRow('QA-BTC');
    if (!/OKX/u.test(btc.cells[2].innerText) || !btc.cells[3].innerText.includes('0,038')
      || btc.querySelectorAll('.rate-range-dot').length !== 2
      || btc.innerText.includes('Binance')) {
      throw Error('Linked filter did not recalculate extremes, spread and scale from visible rates');
    }
    await showDetails('QA-ETH');
    if (shownVenues('QA-ETH') !== 'okx') throw Error('Short OKX source tag was not matched');

    await setFilter('coins', 'qa-btc, qa-eth QA-BTC');
    await waitFor(() => groupOrder().length === 2 && hasBTCAndCandidate() && groupRow('QA-ETH'),
      'Coin filter did not match a deduplicated case-insensitive list');
    await setFilter('coins', 'qa-btc, qa-eth me, ace MOVE me');
    await waitFor(() => visible('В загруженном снимке нет ставок для ME, ACE, MOVE.')
      && visible('Показано монет: 2 из 43') && hasBTCAndCandidate() && groupRow('QA-ETH'),
      'Absent coins must be explained while matches remain visible');
    await setFilter('coins', 'qa-btc, qa-eth QA-BTC');
    await setDisclosure(filterSettings(), false);
    if (filterCount() !== 2 || groupOrder().length !== 2 || shownCandidates() !== 1
      || visible('Ставка от, % за час')) {
      throw Error('Collapsed filter summary did not retain two active groups and their results');
    }
    await setDisclosure(filterSettings(), true);
    if (!filterInput('connected').checked || filterInput('coins').value !== 'qa-btc, qa-eth QA-BTC') {
      throw Error('Reopening filters did not restore the active criteria');
    }
    await setFilter('coins', 'qa-bt');
    await waitFor(() => !groupOrder().length && shownCandidates() === 0,
      'Partial ticker unexpectedly matched an exact ticker');
    await setFilter('coins', 'qa-btc');
    await waitFor(hasBTCAndCandidate, 'Exact ticker did not restore the matching candidate');
    await showDetails('QA-BTC');

    await setFilter('rateFrom', '−0,00375');
    await setFilter('rateTo', '+0.001');
    await waitFor(() => hasBTCAndCandidate() && shownVenues('QA-BTC') === 'bybit_futures,okx_futures',
      'Signed hourly endpoints must be inclusive');
    await setFilter('rateTo', '0.0009999999999999999999999999');
    await waitFor(() => shownVenues('QA-BTC') === 'bybit_futures' && shownCandidates() === 0,
      'The upper rate endpoint rounded into a match, or did not apply to both legs');
    await setFilter('rateTo', '-0.004');
    await waitFor(() => visible('Начальная ставка должна быть меньше конечной или равна ей.'),
      'Inverted hourly range did not show validation');
    await setDisclosure(filterSettings(), false);
    if (!visible('Начальная ставка должна быть меньше конечной или равна ей.')) {
      throw Error('Collapsing filters hid the invalid range message');
    }
    await setDisclosure(filterSettings(), true);
    await setFilter('rateTo', 'oops');
    await waitFor(() => visible('Введите ставки числом'), 'Malformed hourly rate did not show validation');
    await setFilter('rateFrom', '');
    await setFilter('rateTo', '');
    await waitFor(hasBTCAndCandidate, 'Fixing the rate filter did not restore the candidate');

    filterInput('connected').click();
    await showDetails('QA-BTC');
    await waitFor(() => shownVenues('QA-BTC') === 'bybit_futures,okx_futures,binance_futures',
      'All source venues should return when linked-only is unchecked');
    await setFilter('payoutFrom', utcMinute(shortFundingMs));
    await setFilter('payoutTo', utcMinute(longFundingMs));
    await waitFor(() => hasBTCAndCandidate() && shownVenues('QA-BTC') === 'bybit_futures,okx_futures',
      'The UTC payout filter did not include both midnight-spanning endpoints');
    await setFilter('payoutFrom', utcMinute(shortFundingMs + minuteMs));
    await waitFor(() => shownVenues('QA-BTC') === 'bybit_futures' && shownCandidates() === 0,
      'A candidate remained after its first payout fell outside the UTC window');
    await setFilter('payoutFrom', utcMinute(longFundingMs + minuteMs));
    await waitFor(() => visible('Укажите корректное окно выплат'), 'Inverted payout window did not show validation');
    resetFilters();
    await waitFor(() => groupOrder().length === snapshot.rateGroups.length && shownCandidates() === 1
      && filterCount() === 0
      && !filterInput('connected').checked && Object.keys(filterLabels)
        .filter(field => field !== 'connected').every(field => !filterInput(field).value),
    'Reset did not restore unfiltered rows and clear all bounds');
    if ([attempts, catalogCalls, accountChecks, accountLoads, keyChecks].some((count, i) => count !== requestsBefore[i])) {
      throw Error('Editing filters sent a data-provider or account request');
    }
  }
  async function setBybitEnvironment(scope, action, submit, environment) {
    click(action, scope);
    await waitFor(() => scope.querySelector('form select'), 'Bybit environment form unavailable');
    const env = scope.querySelector('select');
    if (scope.querySelector('form input') || env.options.length !== 2) {
      throw Error('Bybit account form exposes a name or an unexpected environment');
    }
    setValue(env, environment, 'change');
    await setDisclosure(accountsSettings(), false);
    await setDisclosure(accountsSettings(), true);
    if (scope.querySelector('form select')?.value !== environment) {
      throw Error('Toggling account settings lost the open form or environment choice');
    }
    await waitFor(() => button(submit, scope), 'environment submit unavailable');
    click(submit, scope);
    await waitFor(() => button('Привязать ключ', scope) &&
      scope.querySelector('.account-environment')?.textContent === (environment === 'testnet' ? 'Testnet' : 'Demo'),
    'account environment not saved');
  }
  async function provideCredentials(scope, fieldCount) {
    const fields = [...scope.querySelectorAll('input[type="password"]')];
    if (fields.length !== fieldCount || fields.some(field => field.value)) {
      throw Error('wrong masked credential fields');
    }
    fields.forEach((field, index) => setValue(field, marker + ['-key', '-secret', '-pass'][index]));
    click('Сохранить ключ аккаунта', scope);
  }
  window.addEventListener('load', async () => {
    try {
      if (preview) {
        await waitFor(() => shownCandidates() === 1 && groupOrder().length === snapshot.rateGroups.length,
          'Preview fixture did not load');
        checkCompactOverview();
        if (preview === 'expanded') await setDisclosure(filterSettings(), true);
        document.body.dataset.qaResult = 'pass';
        return;
      }
      await waitFor(() => visible('Ключ не настроен') && button('Добавить ключ')
        && accountsSettings() && filterSettings(), 'market unavailable after account storage failure');
      if (accountsSettings().open || filterSettings().open || filterCount() !== 0
        || visible('Ставка от, % за час') || visible('Повторить загрузку')) {
        throw Error('Settings, filter fields or errors inside account settings are expanded at startup');
      }
      await setDisclosure(accountsSettings(), true);
      await waitFor(() => button('Повторить загрузку'), 'account load retry unavailable');
      if (!visible('Не удалось открыть локальное хранилище.') || !visible('v0.5.1') || !visible('Paper')
        || passwordField() || visible('Имя профиля') || filterInput('connected').checked) {
        throw Error('startup shows a naming field or wrong database failure state');
      }
      click('Повторить загрузку');
      await waitFor(() => card('bybit') && card('okx'), 'empty cards not restored after account storage retry');
      await setDisclosure(accountsSettings(), false);
      if (attempts !== 0 || visible('QA-BTC')) throw Error('unexpected market data on launch');
      if (!visible('Для знакомства откройте учебный пример без ключей.')) {
        throw Error('The initial screen should point to the key-free example');
      }
      await checkExample();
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
      for (const label of ['проценты за час', 'Мои связки · 0', 'Снимок актуален с учётом задержки',
        'Задержка источника: 15 мин 0 с', 'Порог предупреждения: 16 мин 0 с']) {
        if (!visible(label)) throw Error('Missing: ' + label);
      }
      await checkRateGroups();
      await setDisclosure(filterSettings(), true);
      filterInput('connected').click();
      await waitFor(() => groupOrder().length === 0
        && visible('Подключите хотя бы одну биржу, чтобы увидеть её ставки.'),
      'Empty connected set did not show a specific message');
      filterInput('connected').click();
      await waitFor(() => groupOrder().length === snapshot.rateGroups.length,
        'All source rows did not return with a zero-account profile');
      await setDisclosure(filterSettings(), false);
      await showDetails('QA-BTC');
      await waitFor(() => button('Обновить ставки'), 'manual refresh unavailable');
      click('Обновить ставки');
      await waitFor(() => visible('Учебный отказ источника') && visible('Показан предыдущий снимок.'), 'previous-snapshot warning missing');
      if (!visible('QA-BTC') || attempts !== 2) throw Error('last good snapshot or request count changed');
      await new Promise(resolve => setTimeout(resolve, 31000));
      const agedBybit = rateDetail('QA-BTC', 'bybit_futures')?.innerText;
      if (!visible('Снимок старше порога') || !agedBybit?.includes('Снимок устарел')
        || !agedBybit.includes('15 мин 31 с') || attempts !== 2) {
        throw Error('local freshness update failed');
      }
      await setDisclosure(accountsSettings(), true);
      const bybit = card('bybit');
      const okx = card('okx');
      if (!button('Добавить аккаунт', bybit) || !button('Добавить аккаунт', okx)
        || document.querySelector('.accounts input') || button('Проверить подключение', bybit)) {
        throw Error('empty cards expose account fields or credential actions');
      }
      await setBybitEnvironment(bybit, 'Добавить аккаунт', 'Сохранить аккаунт', 'demo');
      if (button('Добавить аккаунт', bybit)) {
        throw Error('Bybit account can be duplicated');
      }
      await setBybitEnvironment(bybit, 'Сменить среду', 'Сохранить среду', 'testnet');
      click('Привязать ключ', bybit);
      await waitFor(() => bybit.querySelector('input[type="password"]'), 'Bybit credential form unavailable');
      await provideCredentials(bybit, 2);
      await waitFor(() => visible('Не удалось сохранить ключ и подтвердить запись'), 'exchange storage failure not reported');
      assertSecretCleared();
      await waitFor(() => button('Сохранить ключ аккаунта', bybit), 'exchange storage retry unavailable');
      await provideCredentials(bybit, 2);
      await waitFor(() => button('Проверить подключение', bybit)
        && visible('Ключ записан и успешно прочитан из хранилища Windows.'),
      'saved and read-back Bybit credential not recognized');
      assertSecretCleared();
      if (accountChecks || attempts !== 2 || catalogCalls || storageChecks || button('Сменить среду', bybit)) {
        throw Error('binding triggered automatic checks or left route editable');
      }
      click('Проверить хранение ключа', bybit);
      await waitFor(() => visible('Ключ успешно прочитан из хранилища Windows.'), 'local read success not shown');
      if (accountChecks || storageChecks !== 1 || !visible('Чтение аккаунта через API не проверено')) {
        throw Error('local read reported a remote check');
      }
      click('Проверить хранение ключа', bybit);
      await waitFor(() => button('Повторить чтение хранилища', bybit)
        && visible('Не удалось прочитать ключ из хранилища Windows.'), 'local read failure not shown');
      if (button('Проверить подключение', bybit) || button('Сменить среду', bybit)
        || button('Привязать ключ', bybit) || button('Заменить ключ аккаунта', bybit)) {
        throw Error('unavailable storage exposes credential actions');
      }
      assertSecretCleared();
      click('Повторить чтение хранилища', bybit);
      await waitFor(() => button('Проверить подключение', bybit), 'storage recovery not shown');
      if (accountChecks || storageChecks !== 2) throw Error('storage recovery triggered account check');
      click('Проверить подключение', bybit);
      await waitFor(() => visible('Чтение аккаунта подтверждено') && bybit.querySelector('.account-timestamp'),
      'successful account check not shown');
      click('Заменить ключ аккаунта', bybit);
      await waitFor(() => bybit.querySelector('input[type="password"]'), 'exchange replacement form unavailable');
      await provideCredentials(bybit, 2);
      await waitFor(() => visible('Не удалось сохранить ключ и подтвердить запись')
        && visible('Чтение аккаунта через API не проверено') && button('Отмена', bybit),
      'failed replacement did not reload the account status');
      assertSecretCleared();
      click('Отмена', bybit);
      await waitFor(() => document.activeElement?.textContent.trim() === 'Заменить ключ аккаунта',
        'credential trigger focus not restored');

      click('Проверить подключение', bybit);
      await waitFor(() => visible('Возможно, ключ отозван'), 'revoked key reason not shown');
      click('Добавить аккаунт', okx);
      await waitFor(() => button('Привязать ключ', okx), 'OKX Demo account not created directly');
      if (button('Добавить аккаунт', okx) || button('Сменить среду', okx) || okx.querySelector('form')
        || okx.querySelector('.account-environment')?.textContent !== 'Demo') {
        throw Error('OKX slot can be duplicated or exposes the wrong environment');
      }
      click('Привязать ключ', okx);
      await waitFor(() => okx.querySelector('input[type="password"]'), 'OKX credential form unavailable');
      await provideCredentials(okx, 3);
      await waitFor(() => button('Проверить подключение', okx) && button('Обновить инструменты'),
        'saved OKX credential or catalog action unavailable');
      assertSecretCleared();
      click('Проверить подключение', okx);
      await waitFor(() => visible('Проверка выявила ограничение прав или режима счёта'), 'restricted account reason not shown');
      await setDisclosure(accountsSettings(), false);

      click('Обновить инструменты');
      await waitFor(() => visible('Мои связки · 1') && visible('0,00475'), 'candidate not shown');
      checkCompactOverview();
      const candidateRow = document.querySelector('.candidate-table tbody tr').innerText;
      const candidateHelp = document.querySelector('.opportunities details.table-help');
      if (candidateHelp?.open !== false) throw Error('Candidate methodology is open by default');
      await setDisclosure(candidateHelp, true);
      const candidatePanel = panelText('.opportunities');
      const candidateColumns = panelText('.candidate-table thead');
      if (!['BTCUSDT', 'BTC-USDT-SWAP', 'Данные устарели', 'Рассчитать']
        .every(label => candidateRow.includes(label)) || !candidateColumns.includes('Расчёт Paper')) {
        throw Error('Candidate legs, freshness or calculator control not shown');
      }
      if (!candidateColumns.includes('Разница за час') || !candidateColumns.includes('процентные пункты')
        || !candidatePanel.includes('Из часовой ставки Short вычитаем часовую ставку Long. Разница выражена в процентных пунктах.')
        || usesAbbreviatedPercentagePoints(candidatePanel)) {
        throw Error('The personal spread needs explicit hourly units and direction');
      }
      await setDisclosure(candidateHelp, false);
      await checkMarketTrade();
      await waitFor(() => button('Обновить инструменты'), 'catalog retry unavailable');
      click('Обновить инструменты');
      await waitFor(() => visible('Учебный отказ каталога') && visible('Мои связки · 1') &&
        visible('Часть спецификаций не загрузилась'), 'catalog failure lost candidate or partial status');
      await setDisclosure(filterSettings(), true);
      await checkFiltersWithBothAccounts();
      filterInput('connected').click();
      await showDetails('QA-BTC');
      await setDisclosure(accountsSettings(), true);
      click('Отключить ключ', okx);
      await waitFor(() => button('Подтвердить отключение', okx), 'disconnect confirmation unavailable');
      click('Отмена', okx);
      await waitFor(() => button('Отключить ключ', okx), 'disconnect cancel unavailable');
      if (!visible('Мои связки · 1')) throw Error('cancelled disconnect removed candidate');
      click('Отключить ключ', okx);
      await waitFor(() => button('Подтвердить отключение', okx), 'disconnect confirmation unavailable on retry');
      click('Подтвердить отключение', okx);
      await waitFor(() => visible('Ключ аккаунта отключён.') && visible('Мои связки · 0')
        && button('Привязать ключ', okx) && shownVenues('QA-BTC') === 'bybit_futures',
        'Disconnection was not immediately projected into the overview and candidates');
      if (!groupRow('QA-BTC')?.innerText.includes('Одна площадка') || groupRow('QA-ETH')
        || !groupRow('QA-FUTURE') || shownCandidates()) {
        throw Error('Only one linked exchange should preserve its rates without calculating a pair');
      }
      filterInput('connected').click();
      await waitFor(() => shownVenues('QA-BTC') === 'bybit_futures,okx_futures,binance_futures',
        'Unchecked filter should restore all rates after disconnect');
      if (attempts !== 2 || accountChecks !== 3 || storageChecks !== 2 || catalogCalls !== 2
        || unexpectedCommands.length || button('Добавить аккаунт', okx) || button('Сменить среду', okx)
        || groupRow('QA-BTC')?.querySelectorAll('.rate-range-dot').length !== 3) {
        throw Error('unexpected external requests or disconnected profile removed');
      }
      document.body.dataset.qaResult = 'pass';
    } catch (error) { document.body.dataset.qaResult = error.message; }
  });
}

const dist = fileURLToPath(new URL('../../apps/desktop/dist/', import.meta.url));
const csp = "default-src 'self'; script-src 'self' 'nonce-fundingqa'; object-src 'none'; frame-src 'none'; base-uri 'none'";
const page = (await readFile(path.join(dist, 'index.html'), 'utf8'))
  .replace('<head>', '<head><script nonce="fundingqa">(' + testPage.toString() + ')()</script>');
const files = new Map([['/', ['text/html; charset=utf-8', page]]]);
for (const name of await readdir(path.join(dist, 'assets'))) {
  const type = name.endsWith('.js') ? 'text/javascript' : 'text/css';
  files.set('/assets/' + name, [type, await readFile(path.join(dist, 'assets', name))]);
}
const server = createServer((request, response) => {
  const resource = files.get(request.url.split('?')[0]);
  if (!resource) { response.writeHead(404).end(); return; }
  response.writeHead(200, { 'Content-Type': resource[0], 'Content-Security-Policy': csp }).end(resource[1]);
});
const profile = await mkdtemp(path.join(tmpdir(), 'funding-window-'));
try {
  await new Promise((resolve, reject) => server.once('error', reject).listen(0, '127.0.0.1', resolve));
  const browserArgs = ['--headless', '--disable-gpu', '--disable-background-networking', '--no-first-run'];
  const url = 'http://127.0.0.1:' + server.address().port + '/';
  const browserOptions = { windowsHide: true, timeout: 30000 };
  const run = promisify(execFile);
  const edge = path.join(process.env['ProgramFiles(x86)'], 'Microsoft', 'Edge', 'Application', 'msedge.exe');
  const launch = (exe, name, args) => run(exe,
    ['--user-data-dir=' + path.join(profile, name), ...browserArgs, ...args], browserOptions);
  const smoke = (exe, width) => launch(exe, `smoke-${width}`, [
    `--window-size=${width},720`, '--dump-dom', '--virtual-time-budget=50000', url,
  ]);
  let executable = edge;
  let { stdout } = await smoke(executable, 960);
  // Some Edge installations exit without a DOM. Chrome supports the same headless flags.
  if (!stdout.trim()) {
    executable = path.join(process.env.ProgramFiles, 'Google', 'Chrome', 'Application', 'chrome.exe');
    ({ stdout } = await smoke(executable, 960));
    console.log('Browser: Chrome');
  } else {
    console.log('Browser: Edge');
  }
  const assertScenario = (dom, width) => {
    assert.equal(dom.match(/<body[^>]*data-qa-result="([^"]+)"/)?.[1], 'pass', `Funding window scenario at ${width}px`);
    const viewport = dom.match(/<body[^>]*data-qa-viewport="([^"]+)"/)?.[1];
    const contentWidth = Number(viewport?.split('×')[0]);
    assert(contentWidth <= width && contentWidth >= width - 40, `Expected content width near ${width}px, observed ${viewport}`);
    console.log(`PASS ${viewport}: compact disclosures, candidates, filters, accounts and calculator`);
  };
  assertScenario(stdout, 960);
  const narrow = await smoke(executable, 500);
  assertScenario(narrow.stdout, 500);
  if (process.argv.includes('--screenshot')) {
    for (const [mode, imageName] of [['folded', 'window'], ['expanded', 'filters']]) {
      const screenshot = fileURLToPath(new URL(`../../apps/desktop/src-tauri/target/v0.5.1-${imageName}-qa.png`, import.meta.url));
      const output = await launch(executable, mode, [
        '--window-size=960,720', '--dump-dom', '--virtual-time-budget=5000', '--screenshot=' + screenshot,
        url + '?preview=' + mode,
      ]);
      assertScenario(output.stdout, 960);
      console.log(`Screenshot: ${screenshot}`);
    }
  }
} finally {
  server.close();
  if (path.dirname(path.resolve(profile)) === path.resolve(tmpdir()) && path.basename(profile).startsWith('funding-window-')) {
    await rm(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 150 });
  }
}
