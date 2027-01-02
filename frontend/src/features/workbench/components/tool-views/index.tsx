import type { ReactNode } from "react";

import { cards } from "@/components/ai-elements/tool-renderers/shared";
import { renderKnowledgeSearch } from "@/components/ai-elements/tool-renderers/knowledge";
import {
  renderBooksAutoSync,
  renderCryptoFuturesTradeStats,
  renderInvoiceList,
  renderLedgerBalanceSheet,
  renderLedgerCashFlow,
  renderLedgerIncomeStatement,
  renderLedgerIntegrityCheck,
  renderLedgerListTransactions,
  renderLedgerTrialBalance,
  renderMexcFuturesFillSync,
  renderReconciliationReport,
  renderTradingFeeSummary,
  renderTradingPnlBySymbol,
  renderVenueFillsImport,
} from "@/components/ai-elements/tool-renderers/accounting";
import { renderWebSearch, renderWebSearchSuggest } from "@/components/ai-elements/tool-renderers/search";
import { renderCliRun } from "@/components/ai-elements/tool-renderers/terminal";
import { renderConnectorTools } from "@/components/ai-elements/tool-renderers/connector";
import {
  renderBibleVerse,
  renderDefinition,
  renderPoem,
  renderQuran,
} from "@/components/ai-elements/tool-renderers/typographic";
import { renderForecast, renderWeather } from "@/components/ai-elements/tool-renderers/weather";
import { renderMedia } from "@/components/ai-elements/tool-renderers/media";
import {
  chart,
  klinesSeries,
  renderCryptoPrice,
  renderCurrency,
  renderMarketStructure,
  renderTicker24,
  tiingoSeries,
  twelveSeries,
} from "@/components/ai-elements/tool-renderers/finance";
import { renderGeocode, renderIpLocation, renderIss } from "@/components/ai-elements/tool-renderers/geo";
import {
  bookCards,
  drinkCards,
  flightStateCards,
  jikanCards,
  mealCards,
  paperCards,
  quakeCards,
  recentFlightCards,
  renderSpacexLaunch,
  repoCards,
  spacexList,
} from "@/components/ai-elements/tool-renderers/cards";

import { isRecord, parseMaybeJson } from "./format";
import { FallbackView } from "./fallback";
import { ComposioConnectHint } from "@/features/connector/components/composio-connect-hint";
import {
  binanceKlineSeries,
  renderBinanceBalances,
  renderBinanceDepth,
  renderBinanceFuturesPositions,
  renderMexcFuturesPositions,
  renderBinanceFuturesRiskAudit,
  renderBinanceFuturesAuditData,
  renderBinanceOpenOrders,
  renderBinanceTa,
  renderCryptoScreener,
  renderCryptoScreenerData,
  renderFundingArb,
} from "@/components/ai-elements/tool-renderers/finance";
import { renderDeskData } from "@/components/ai-elements/tool-renderers/desk";
import { renderSecurityModules, renderSecurityScan } from "@/components/ai-elements/tool-renderers/security";
import { renderScoutLeads, renderScoutVerifyEmail } from "@/components/ai-elements/tool-renderers/scout";
import { renderNeurosploitAudit } from "@/components/ai-elements/tool-renderers/neurosploit";
import {
  renderCivitaiImage,
  renderCivitaiWorkflow,
  renderCivitaiSubmit,
} from "@/components/ai-elements/tool-renderers/media-generation";
import { renderMediaAnimation } from "@/components/ai-elements/tool-renderers/media-animation";
import { renderMedia3d } from "@/components/ai-elements/tool-renderers/media-3d";
import { renderMediaStoryboard } from "@/components/ai-elements/tool-renderers/media-storyboard";
import { renderMediaVideo } from "@/components/ai-elements/tool-renderers/media-video";
import { renderMediaCaptions } from "@/components/ai-elements/tool-renderers/media-captions";
import { renderMediaEdit } from "@/components/ai-elements/tool-renderers/media-edit";
import { renderMediaCutout } from "@/components/ai-elements/tool-renderers/media-cutout";
import { renderMediaEnhance } from "@/components/ai-elements/tool-renderers/media-enhance";
import { renderMediaIsolate } from "@/components/ai-elements/tool-renderers/media-isolate";
import { renderMediaTitle } from "@/components/ai-elements/tool-renderers/media-title";
import { renderMediaChroma, renderMediaDenoise } from "@/components/ai-elements/tool-renderers/media-fx";
import { renderMedia3dModel } from "@/components/ai-elements/tool-renderers/media-3d-model";
import { renderMediaLevel } from "@/components/ai-elements/tool-renderers/media-level";
import { renderMediaMesh } from "@/components/ai-elements/tool-renderers/media-mesh";
import { renderMediaVector } from "@/components/ai-elements/tool-renderers/media-vector";
import { renderMediaWorld } from "@/components/ai-elements/tool-renderers/media-world";
import { renderMediaRig } from "@/components/ai-elements/tool-renderers/media-rig";
import {
  renderComputerAction,
  renderComputerApps,
  renderComputerClipboard,
  renderComputerDisplays,
  renderComputerFind,
  renderComputerLaunch,
  renderComputerNotifications,
  renderComputerPermissions,
  renderComputerSnapshot,
  renderComputerStatus,
  renderComputerWait,
  renderComputerWindows,
} from "@/components/ai-elements/tool-renderers/computer";
import { renderSpeechAudio } from "@/components/ai-elements/tool-renderers/speech";
import {
  renderDataChart,
  renderDataImport,
  renderDataQuery,
  renderDataQueryNl,
  renderDataSchema,
  renderDataTa,
  renderDataFetch,
  renderDataTables,
} from "@/components/ai-elements/tool-renderers/data";

// ── family views — one file per tool family ─────────────────────────────────
import { KeyValueView } from "./atoms";
import {
  renderCodeAsk,
  renderCodeAstEdit,
  renderCodeAstGrep,
  renderCodeCheckpoint,
  renderCodeEdit,
  renderCodeRewind,
  renderCodeGlob,
  renderCodeGrep,
  renderCodeOutline,
  renderCodeRead,
  renderCodeShell,
  renderCodeSubagent,
  renderCodeTodo,
  renderCodeWrite,
} from "./code-views";
import { renderVibeKill, renderVibeList, renderVibeSend, renderVibeSpawn, renderVibeWait } from "./vibe-views";
import { FileCreatedView, FileListView } from "./file-views";
import { BrowserView, CalculationView, CodeGraphView, GenericHumanView, ImageExtractView } from "./generic-views";
import { MarkdownView, PdfPagesView } from "./markdown-views";
import {
  MemoryForgottenView,
  MemoryGraphView,
  MemoryLinesView,
  MemorySavedView,
  SessionStepResultsView,
} from "./memory-views";
import { MarketSquawkView, NewsListView } from "./news-views";
import {
  CountryView,
  DrawCardsView,
  GithubRepoView,
  PokemonView,
  StockFinancialsView,
  SunTimesView,
  TimeZoneView,
  TopHeadlinesView,
} from "./bespoke-views";
import {
  CryptoMarketView,
  CryptoSearchView,
  FinancialTableView,
  PredictionMarketsView,
  SocialFeedView,
  StockQuoteView,
  TrendingView,
} from "./finance-views";
import { CmcFearGreedView, CmcOhlcvView, CmcView } from "./cmc-views";
import {
  MonadChainStatusView,
  MonadGasView,
  MonadLogsView,
  MonadTokenBalanceView,
  MonadTokenInfoView,
  MonadTxReceiptView,
  MonadWalletStatusView,
} from "./monad-views";

// ── registry ────────────────────────────────────────────────────────────────

type StepView = (parsed: unknown, raw: string) => ReactNode;

/** Map tool name → human view. Categories serve many tools; anything
 *  unregistered falls through to the heuristic FallbackView. */
const registry: Record<string, StepView> = {
  // markdown documents
  office_read_document: (p) => {
    const md = unwrapMarkdown(p);
    return md ? <MarkdownView text={md} /> : null;
  },
  office_create_document: (p) => {
    const md = unwrapMarkdown(p);
    return md ? <MarkdownView text={md} /> : null;
  },
  pdf_create_from_markdown: (p) => {
    const v = unwrapEnvelope(p);
    return v ? <FileCreatedView data={v} /> : null;
  },

  // pdf
  pdf_extract_text: (p) => (isRecord(p) ? <PdfPagesView data={p} /> : null),
  pdf_search_text: (p) =>
    isRecord(p)
      ? genericKv({
          pattern: p.pattern,
          result_count: Array.isArray(p.matches) ? p.matches.length : undefined,
          matches: p.matches,
        })
      : null,
  pdf_info: (p) => (isRecord(p) ? genericKv(isRecord(p.metadata) ? p.metadata : p) : null),
  pdf_metadata_get: (p) => (isRecord(p) ? genericKv(isRecord(p.metadata) ? p.metadata : p) : null),
  pdf_page_info: (p) => (isRecord(p) ? genericKv(p) : null),

  // office files
  office_list_files: (p) => (isRecord(p) ? <FileListView data={p} /> : null),
  office_document_info: (p) => (isRecord(p) ? genericKv(p) : null),

  // memory
  memory_search: (_, raw) => <MemoryLinesView text={raw} />,
  memory_graph_search: (_, raw) => <MemoryGraphView text={raw} />,
  memory_save: (p) => (isRecord(p) ? <MemorySavedView data={p} /> : null),
  memory_forget: (p) => (isRecord(p) ? <MemoryForgottenView data={p} /> : null),

  // session history — earlier runs' step outputs (cross-run read surface)
  session_step_results: (p) => (isRecord(p) ? <SessionStepResultsView data={p} /> : null),

  // web search — reuse the shared search result renderer
  web_search: (p) => renderWebSearch(p),
  web_search_suggest: (p) => renderWebSearchSuggest(p),

  // cli — terminal-style command execution view (shared with the chat side)
  cli_run: (p) => renderCliRun(p),

  // knowledge — shared renderer; it unpacks the {hits, note?} envelope itself
  knowledge_search: (p) => renderKnowledgeSearch(p),

  // finance — quotes & history (StockQuoteView stays kawai-specific; history unified to web chart)
  get_stock_price: (p) => (isRecord(p) ? <StockQuoteView data={p} /> : null),
  get_stock_quote: (p) => (isRecord(p) ? <StockQuoteView data={p} /> : null),
  get_stock_detail: (p) => (isRecord(p) ? <StockQuoteView data={p} /> : null),
  trending_stocks: (p) => (isRecord(p) ? <TrendingView data={p} /> : null),
  stock_social_feed: (p) => <SocialFeedView data={p} />,
  get_stock_news: (p) => <NewsListView data={p} />,
  get_reddit_posts: (p) => <NewsListView data={p} />,
  // market squawk (FinancialJuice — headline stream)
  market_squawk: (p) => <MarketSquawkView data={p} />,
  market_squawk_search: (p) => <MarketSquawkView data={p} />,

  // finance — statements
  get_balance_sheet: (p) => (isRecord(p) ? <FinancialTableView data={p} /> : null),
  get_income_statement: (p) => (isRecord(p) ? <FinancialTableView data={p} /> : null),
  get_cashflow: (p) => (isRecord(p) ? <FinancialTableView data={p} /> : null),

  // ── Fase 1: promote web 52 renderers → Workbench (reuse tool-renderers) ──
  // connector
  connector_list_tools: (p) => renderConnectorTools(p),
  connector_find_tools: (p) => renderConnectorTools(p),

  // typographic
  get_bible_verse: (p) => renderBibleVerse(p),
  get_quran_ayah: (p) => renderQuran(p),
  get_quran_surah: (p) => renderQuran(p),
  get_quran_juz: (p) => renderQuran(p),
  get_random_poem: (p) => renderPoem(p),
  search_poems_by_title: (p) => renderPoem(p),
  search_poems_by_author: (p) => renderPoem(p),
  define_word: (p) => renderDefinition(p),

  // weather
  get_weather: (p) => renderWeather(p),
  get_weather_forecast: (p) => renderForecast(p),

  // media (Pexels)
  search_photos: (p) => renderMedia(p),
  get_curated_photos: (p) => renderMedia(p),
  search_videos: (p) => renderMedia(p),

  // finance — currency/crypto
  currency_exchange: (p) => renderCurrency(p),
  get_crypto_price: (p) => renderCryptoPrice(p),
  get_crypto_ticker_24hr: (p) => renderTicker24(p),

  // finance — chart series (shared ChartCard)
  get_stock_history: (p) => chart(twelveSeries(p, "close")),
  get_forex_history: (p) => chart(tiingoSeries(p)),
  get_crypto_klines: (p) => chart(klinesSeries(p)),
  ta_rsi: (p) => chart(twelveSeries(p, "rsi"), "RSI"),
  ta_sma: (p) => chart(twelveSeries(p, "sma"), "SMA"),
  ta_ema: (p) => chart(twelveSeries(p, "ema"), "EMA"),
  ta_macd: (p) => chart(twelveSeries(p, "macd"), "MACD"),
  ta_bbands: (p) => chart(twelveSeries(p, "middle_band"), "BBANDS (mid)"),

  // anime/manga/books/papers
  search_anime: (p) => cards(jikanCards(p)),
  get_top_anime: (p) => cards(jikanCards(p)),
  get_seasonal_anime: (p) => cards(jikanCards(p)),
  search_manga: (p) => cards(jikanCards(p)),
  get_top_manga: (p) => cards(jikanCards(p)),
  search_recipe: (p) => cards(mealCards(p)),
  get_recipes_by_ingredient: (p) => cards(mealCards(p)),
  search_cocktail: (p) => cards(drinkCards(p)),
  get_cocktails_by_ingredient: (p) => cards(drinkCards(p)),
  search_books: (p) => cards(bookCards(p)),
  search_github_repos: (p) => cards(repoCards(p)),
  search_papers: (p) => cards(paperCards(p)),

  // geo / space / quakes / flights
  geocode: (p) => renderGeocode(p),
  get_ip_location: (p) => renderIpLocation(p),
  get_iss_position: (p) => renderIss(p),
  get_recent_earthquakes: (p) => cards(quakeCards(p)),
  get_earthquakes_by_region: (p) => cards(quakeCards(p)),
  get_significant_earthquakes: (p) => cards(quakeCards(p)),
  get_flights_in_area: (p) => cards(flightStateCards(p)),
  get_recent_flights: (p) => cards(recentFlightCards(p)),
  get_spacex_latest_launch: (p) => renderSpacexLaunch(p),
  get_spacex_rockets: (p) => cards(spacexList(p)),
  get_spacex_upcoming_launches: (p) => cards(spacexList(p)),

  // ── Fase 2: eliminate FallbackView — every remaining tool gets a human view ──
  // browser (plain HTTP / webview chain)
  browser_content_extract: (p) => (isRecord(p) ? <BrowserView data={p} /> : <MarkdownView text={String(p)} />),
  browser_json_extract: (p, raw) => (isRecord(p) ? <GenericHumanView data={p} raw={raw} /> : null),
  browser_links_extract: (p) => (isRecord(p) ? <GenericHumanView data={p} raw={JSON.stringify(p)} /> : null),
  browser_markdown_extract: (p) => (isRecord(p) ? <BrowserView data={p} /> : null),
  browser_scrape_elements: (p, raw) => (isRecord(p) ? <GenericHumanView data={p} raw={raw} /> : null),
  web_read: (p) => (isRecord(p) ? <BrowserView data={p} /> : null),

  // codegraph
  codegraph_explore: (p, raw) => <CodeGraphView data={p} raw={raw} />,
  codegraph_status: (p) => (isRecord(p) ? <GenericHumanView data={p} raw={JSON.stringify(p)} /> : null),

  // vibe coding — code-tools envelopes (shared code-views.tsx, also
  // registered in the chat inspector registry)
  code_read: renderCodeRead,
  code_outline: renderCodeOutline,
  code_grep: renderCodeGrep,
  code_ast_grep: renderCodeAstGrep,
  code_ast_edit: renderCodeAstEdit,
  code_glob: renderCodeGlob,
  code_edit: renderCodeEdit,
  code_write: renderCodeWrite,
  code_shell: renderCodeShell,
  code_subagent: renderCodeSubagent,
  code_todo: renderCodeTodo,
  code_ask: renderCodeAsk,
  code_checkpoint: renderCodeCheckpoint,
  code_rewind: renderCodeRewind,
  // Vibe director worker controls (flat kind-tagged envelopes)
  vibe_spawn: renderVibeSpawn,
  vibe_send: renderVibeSend,
  vibe_list: renderVibeList,
  vibe_wait: renderVibeWait,
  vibe_kill: renderVibeKill,

  // composio (tool discovery + execute) — execute/authorize carry the
  // "Connect X to continue" banner for not-yet-connected toolkits the step
  // touched (discovery results only list already-connected apps, so the
  // banner is a no-op there).
  composio_list_toolkits: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  composio_list_tools: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  composio_execute: (p, raw) => (
    <>
      <GenericHumanView data={p} raw={raw} />
      <ComposioConnectHint data={p} raw={raw} />
    </>
  ),
  composio_authorize: (p, raw) => (
    <>
      <GenericHumanView data={p} raw={raw} />
      <ComposioConnectHint data={p} raw={raw} />
    </>
  ),
  composio_list_connections: (p, raw) => <GenericHumanView data={p} raw={raw} />,

  // calculation
  calculate: (p) => (isRecord(p) ? <CalculationView data={p} /> : null),

  // crypto (keyless market + TA)
  crypto_price: (p) => renderTicker24(p),
  crypto_klines: (p) => chart(binanceKlineSeries(p)),
  crypto_depth: (p) => renderBinanceDepth(p),
  crypto_ta_analyze: (p) => renderBinanceTa(p),
  crypto_market_structure: (p) => renderMarketStructure(p),
  crypto_balances: (p) => renderBinanceBalances(p),
  crypto_open_orders: (p) => renderBinanceOpenOrders(p),
  binance_futures_positions: (p) => renderBinanceFuturesPositions(p),
  mexc_futures_positions: (p) => renderMexcFuturesPositions(p),
  binance_futures_risk_audit: (p) => renderBinanceFuturesRiskAudit(p),
  binance_coinm_risk_audit: (p) => renderBinanceFuturesRiskAudit(p),
  binance_futures_audit_data: (p) => renderBinanceFuturesAuditData(p),
  mexc_futures_risk_audit: (p) => renderBinanceFuturesRiskAudit(p),
  mexc_futures_audit_data: (p) => renderBinanceFuturesAuditData(p),
  crypto_screener: (p) => renderCryptoScreener(p),
  crypto_screener_data: (p) => renderCryptoScreenerData(p),
  crypto_funding_arb: (p) => renderFundingArb(p),
  desk_data: (p) => renderDeskData(p),
  security_scan: (p) => renderSecurityScan(p),
  security_recon: (p) => renderSecurityScan(p),
  security_subdomains: (p) => renderSecurityScan(p),
  security_modules: (p) => renderSecurityModules(p),
  neurosploit_audit: (p) => renderNeurosploitAudit(p),
  scout_leads: (p) => renderScoutLeads(p),
  scout_verify_email: (p) => renderScoutVerifyEmail(p),

  // media generation (builtin.generator, Civitai-backed) — image one-shot + submit/fetch lanes
  media_generate_image: (p) => renderCivitaiImage(p),
  media_video_fetch: (p) => renderCivitaiWorkflow(p),
  media_music_fetch: (p) => renderCivitaiWorkflow(p),
  media_model3d_fetch: (p) => renderCivitaiWorkflow(p),
  media_video_submit: (p) => renderCivitaiSubmit(p),
  media_music_submit: (p) => renderCivitaiSubmit(p),
  media_model3d_submit: (p) => renderCivitaiSubmit(p),
  media_animation_render: (p) => renderMediaAnimation(p),
  media_3d_render: (p) => renderMedia3d(p),
  media_3d_model: (p) => renderMedia3dModel(p),
  media_level_design: (p) => renderMediaLevel(p),
  media_mesh_optimize: (p) => renderMediaMesh(p),
  media_vector_draw: (p) => renderMediaVector(p),
  media_world_generate: (p) => renderMediaWorld(p),
  media_rig_animate: (p) => renderMediaRig(p),
  media_storyboard: (p) => renderMediaStoryboard(p),
  media_video_render: (p) => renderMediaVideo(p),
  media_edit: (p) => renderMediaEdit(p),
  media_caption: (p) => renderMediaCaptions(p),
  media_cutout: (p) => renderMediaCutout(p),
  media_enhance: (p) => renderMediaEnhance(p),
  media_isolate: (p) => renderMediaIsolate(p),
  media_title: (p) => renderMediaTitle(p),
  media_chroma_key: (p) => renderMediaChroma(p),
  media_denoise: (p) => renderMediaDenoise(p),
  // computer use — the builtin.computer lane (same implementation as the
  // chat registry; one view file, two registrations)
  computer_snapshot: (p) => renderComputerSnapshot(p),
  computer_find: (p) => renderComputerFind(p),
  computer_wait: (p) => renderComputerWait(p),
  computer_launch: (p) => renderComputerLaunch(p),
  computer_close_app: (p) => renderComputerAction(p),
  computer_click: (p) => renderComputerAction(p),
  computer_type: (p) => renderComputerAction(p),
  computer_set_value: (p) => renderComputerAction(p),
  computer_form_action: (p) => renderComputerAction(p),
  computer_key: (p) => renderComputerAction(p),
  computer_scroll: (p) => renderComputerAction(p),
  computer_focus_window: (p) => renderComputerAction(p),
  computer_window: (p) => renderComputerAction(p),
  computer_hover: (p) => renderComputerAction(p),
  computer_list_apps: (p) => renderComputerApps(p),
  computer_list_windows: (p) => renderComputerWindows(p),
  computer_list_displays: (p) => renderComputerDisplays(p),
  computer_list_notifications: (p) => renderComputerNotifications(p),
  computer_dismiss_notification: (p) => renderComputerNotifications(p),
  computer_dismiss_all_notifications: (p) => renderComputerNotifications(p),
  computer_status: (p) => renderComputerStatus(p),
  computer_permissions: (p) => renderComputerPermissions(p),
  computer_clipboard_get: (p) => renderComputerClipboard(p),
  computer_clipboard_set: (p) => renderComputerClipboard(p),
  computer_clipboard_clear: (p) => renderComputerClipboard(p),
  speech_synthesize: (p) => renderSpeechAudio(p),

  // accounting — trading-books wedge (ledger view of exchange fills)
  venue_fills_import: (p) => renderVenueFillsImport(p),
  mexc_futures_fill_sync: (p) => renderMexcFuturesFillSync(p),
  crypto_futures_trade_stats: (p) => renderCryptoFuturesTradeStats(p),
  trading_pnl_by_symbol: (p) => renderTradingPnlBySymbol(p),
  trading_fee_summary: (p) => renderTradingFeeSummary(p),
  ledger_integrity_check: (p) => renderLedgerIntegrityCheck(p),
  ledger_list_transactions: (p) => renderLedgerListTransactions(p),
  ledger_trial_balance: (p) => renderLedgerTrialBalance(p),
  ledger_balance_sheet: (p) => renderLedgerBalanceSheet(p),
  ledger_income_statement: (p) => renderLedgerIncomeStatement(p),
  ledger_cash_flow: (p) => renderLedgerCashFlow(p),
  invoice_list: (p) => renderInvoiceList(p),
  books_auto_sync: (p) => renderBooksAutoSync(p),
  reconcile_run: (p) => renderReconciliationReport(p),
  reconcile_csv: (p) => renderReconciliationReport(p),
  // binance stocks — bid/ask quote + symbol metadata (records, no dedicated view yet)
  stock_quote: (p) => (isRecord(p) ? genericKv(p) : null),
  stock_info: (p) => (isRecord(p) ? genericKv(p) : null),

  // analytics — data_* (polars over office store / sql)
  data_fetch: (p) => renderDataFetch(p),
  data_schema: (p) => renderDataSchema(p),
  data_query: (p) => renderDataQuery(p),
  data_query_nl: (p) => renderDataQueryNl(p),
  data_ta: (p) => renderDataTa(p),
  data_chart: (p) => renderDataChart(p),
  data_chart_nl: (p) => renderDataChart(p), // NL variant: AnswerArtifact with the chart envelope in context.chart
  data_tables: (p) => renderDataTables(p),
  data_import: (p) => renderDataImport(p),

  // office / pdf remaining
  office_create: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  office_create_deck: (p) => {
    const v = unwrapEnvelope(p);
    return v ? <FileCreatedView data={v} /> : null;
  },
  office_edit: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  office_export_deck: (p) => {
    const v = unwrapEnvelope(p);
    return v ? <FileCreatedView data={v} /> : null;
  },
  office_markdown_read: (p) =>
    isRecord(p) && typeof p.markdown === "string" ? <MarkdownView text={p.markdown} /> : null,
  office_restore_backup: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  convert_document: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  new_deck: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  extract_text: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  office_extract_images: (p) => (isRecord(p) ? <ImageExtractView data={p} /> : null),
  pdf_extract_images: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  pdf_merge: (p) => {
    const v = unwrapEnvelope(p);
    return v ? <FileCreatedView data={v} /> : null;
  },
  pdf_split: (p) => (isRecord(p) && isRecord(p.data) ? <FileListView data={p.data} /> : null),
  pdf_metadata_set: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  pdf_replace_text: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  pdf_search_replace: (p, raw) => <GenericHumanView data={p} raw={raw} />,

  // diagrams / graph
  diagram: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  diagram_generate: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  diagram_render: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  graph_list: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  graph_search: (p, raw) => <GenericHumanView data={p} raw={raw} />,

  // generated — gaming / food-drink / knowledge / utility (cards / key-value humanized)
  get_all_fruits: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_anime_detail: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_book_by_isbn: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_chuck_norris_joke: (p) => (isRecord(p) && typeof p.value === "string" ? <MarkdownView text={p.value} /> : null),
  get_competitions: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_competition_matches: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_competition_scorers: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_competition_standings: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  // bespoke top-10 (polish)
  get_country_info: (p) => (isRecord(p) ? <CountryView data={p} /> : null),
  get_crypto_market: (p) => <CryptoMarketView data={p} />,
  get_crypto_orderbook: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_earnings_data: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_food_by_barcode: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_fruit_info: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_github_repo: (p) => (isRecord(p) ? <GithubRepoView data={p} /> : null),
  get_github_user: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_insider_transactions: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_joke: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_macro_indicators: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_match_detail: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_news_sentiment: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_news_sources: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_on_this_day: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_person_info: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_pokemon: (p) => (isRecord(p) ? <PokemonView data={p} /> : null),
  get_pokemon_species: (p) => (isRecord(p) ? <PokemonView data={p} /> : null),
  get_pokemon_type: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_prediction_markets: (p) => <PredictionMarketsView data={p} />,
  get_public_holidays: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_random_cocktail: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_random_recipe: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  tastedive_recommendations: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_sector_performance: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_star_wars_films: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_star_wars_planet: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_stock_financials: (p) => <StockFinancialsView data={p} />,
  get_stock_fundamentals: (p) => <StockFinancialsView data={p} />,
  get_sun_times: (p) => (isRecord(p) ? <SunTimesView data={p} /> : null),
  get_supported_currencies: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_team_info: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_team_matches: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_time_in_timezone: (p) => (isRecord(p) ? <TimeZoneView data={p} /> : null),
  hacker_news_top_stories: (p) => <TopHeadlinesView data={p} />,
  get_trivia_categories: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_trivia_questions: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_tv_schedule: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_tv_show_detail: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_tv_show_seasons: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  get_verified_market_snapshot: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  draw_cards: (p) => (isRecord(p) ? <DrawCardsView data={p} /> : null),
  list_recipe_categories: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  search_album: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  office_edit_document: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  search_artist: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  search_crypto: (p) => (isRecord(p) ? <CryptoSearchView data={p} /> : null),
  search_food_products: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  search_star_wars_people: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  search_stock: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  search_tv_show: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  stock_sentiment: (p, raw) => <GenericHumanView data={p} raw={raw} />,
  validate_email: (p, raw) => <GenericHumanView data={p} raw={raw} />,

  // coinmarketcap (generated) — raw upstream {status, data} envelope; the
  // smart CmcView dispatches on the data shape (quote rows / cards / kv).
  altcoin_season_historical: (p) => <CmcView parsed={p} />,
  altcoin_season_latest: (p) => <CmcView parsed={p} />,
  api_key_info: (p) => <CmcView parsed={p} />,
  content_posts_comments: (p) => <CmcView parsed={p} />,
  content_posts_latest: (p) => <CmcView parsed={p} />,
  content_posts_top: (p) => <CmcView parsed={p} />,
  crypto_categories: (p) => <CmcView parsed={p} />,
  crypto_category: (p) => <CmcView parsed={p} />,
  crypto_info: (p) => <CmcView parsed={p} />,
  crypto_listings_historical: (p) => <CmcView parsed={p} />,
  crypto_listings_latest: (p) => <CmcView parsed={p} />,
  crypto_map: (p) => <CmcView parsed={p} />,
  crypto_multiplier: (p) => <CmcView parsed={p} />,
  crypto_quotes_historical: (p) => <CmcView parsed={p} />,
  crypto_quotes_latest: (p) => <CmcView parsed={p} />,
  derivatives_liquidations_crypto_latest: (p) => <CmcView parsed={p} />,
  derivatives_liquidations_exchange_latest: (p) => <CmcView parsed={p} />,
  derivatives_liquidations_quotes_latest: (p) => <CmcView parsed={p} />,
  derivatives_market_pairs_latest: (p) => <CmcView parsed={p} />,
  dex_holder_count: (p) => <CmcView parsed={p} />,
  dex_holder_detail: (p) => <CmcView parsed={p} />,
  dex_holders: (p) => <CmcView parsed={p} />,
  dex_liquidity_change_list: (p) => <CmcView parsed={p} />,
  dex_listings_info: (p) => <CmcView parsed={p} />,
  dex_listings_quotes: (p) => <CmcView parsed={p} />,
  dex_meme_list: (p) => <CmcView parsed={p} />,
  dex_multiplier: (p) => <CmcView parsed={p} />,
  dex_networks: (p) => <CmcView parsed={p} />,
  dex_pairs_quotes_latest: (p) => <CmcView parsed={p} />,
  dex_pairs_trade_latest: (p) => <CmcView parsed={p} />,
  dex_platform_detail: (p) => <CmcView parsed={p} />,
  dex_platform_list: (p) => <CmcView parsed={p} />,
  dex_search: (p) => <CmcView parsed={p} />,
  dex_security_detail: (p) => <CmcView parsed={p} />,
  dex_spot_pairs_latest: (p) => <CmcView parsed={p} />,
  dex_token_info: (p) => <CmcView parsed={p} />,
  dex_token_liquidity: (p) => <CmcView parsed={p} />,
  dex_token_pools: (p) => <CmcView parsed={p} />,
  dex_token_price: (p) => <CmcView parsed={p} />,
  dex_token_transactions: (p) => <CmcView parsed={p} />,
  exchange_assets: (p) => <CmcView parsed={p} />,
  exchange_derivatives_list: (p) => <CmcView parsed={p} />,
  exchange_derivatives_market_pairs_latest: (p) => <CmcView parsed={p} />,
  exchange_info: (p) => <CmcView parsed={p} />,
  exchange_map: (p) => <CmcView parsed={p} />,
  exchange_quotes_historical: (p) => <CmcView parsed={p} />,
  fear_and_greed_historical: (p) => <CmcFearGreedView parsed={p} />,
  fear_and_greed_latest: (p) => <CmcFearGreedView parsed={p} />,
  fiat_map: (p) => <CmcView parsed={p} />,
  flipside_fcas_listings_latest: (p) => <CmcView parsed={p} />,
  flipside_fcas_quotes_latest: (p) => <CmcView parsed={p} />,
  global_metrics_quotes_historical: (p) => <CmcView parsed={p} />,
  global_metrics_quotes_latest: (p) => <CmcView parsed={p} />,
  index_cmc100_historical: (p) => <CmcView parsed={p} />,
  index_cmc100_latest: (p) => <CmcView parsed={p} />,
  index_cmc20_historical: (p) => <CmcView parsed={p} />,
  index_cmc20_latest: (p) => <CmcView parsed={p} />,
  kline_candles: (p) => <CmcOhlcvView parsed={p} />,
  kline_points: (p) => <CmcOhlcvView parsed={p} />,
  dex_pairs_ohlcv_historical: (p) => <CmcOhlcvView parsed={p} />,
  dex_pairs_ohlcv_latest: (p) => <CmcOhlcvView parsed={p} />,
  postman_collection: (p) => <CmcView parsed={p} />,
  price_conversion: (p) => <CmcView parsed={p} />,
  rwa_assets_list: (p) => <CmcView parsed={p} />,
  rwa_info: (p) => <CmcView parsed={p} />,
  rwa_issuers: (p) => <CmcView parsed={p} />,
  rwa_issuers_list: (p) => <CmcView parsed={p} />,
  rwa_map: (p) => <CmcView parsed={p} />,
  rwa_quotes_latest: (p) => <CmcView parsed={p} />,
  simple_price: (p) => <CmcView parsed={p} />,

  // monad agent tools — camelCase structs + `chain` stamp
  monad_wallet_status: (p) => (isRecord(p) ? <MonadWalletStatusView data={p} /> : null),
  monad_token_balance: (p) => (isRecord(p) ? <MonadTokenBalanceView data={p} /> : null),
  monad_allowance: (p) => (isRecord(p) ? <MonadTokenBalanceView data={p} /> : null),
  monad_token_info: (p) => (isRecord(p) ? <MonadTokenInfoView data={p} /> : null),
  monad_gas_price: (p) => (isRecord(p) ? <MonadGasView data={p} /> : null),
  monad_chain_status: (p) => (isRecord(p) ? <MonadChainStatusView data={p} /> : null),
  monad_tx_receipt: (p) => (isRecord(p) ? <MonadTxReceiptView data={p} /> : null),
  monad_logs: (p) => (isRecord(p) ? <MonadLogsView data={p} /> : null),

  // analytics — export result is a stored file ({fileId, filename, format,
  // rows, bytes}) → the file-created card opens it in the preview
  data_export: (p) => (isRecord(p) ? <FileCreatedView data={p} /> : null),
};

function genericKv(o: Record<string, unknown>): ReactNode {
  const entries: Array<[string, ReactNode]> = [];
  for (const [k, v] of Object.entries(o)) {
    if (v == null) continue;
    const label = k.replace(/_/g, " ");
    if (typeof v === "string" || typeof v === "number" || typeof v === "boolean") {
      entries.push([label, String(v)]);
    } else if (Array.isArray(v)) {
      entries.push([
        label,
        v.length === 0 ? (
          "—"
        ) : (
          <code className="font-mono text-xs" key={label}>
            {JSON.stringify(v).slice(0, 300)}
          </code>
        ),
      ]);
    } else if (isRecord(v)) {
      entries.push([
        label,
        <code className="font-mono text-xs" key={label}>
          {JSON.stringify(v).slice(0, 300)}
        </code>,
      ]);
    }
  }
  return entries.length > 0 ? <KeyValueView entries={entries} /> : null;
}

// ── public API ──────────────────────────────────────────────────────────────

/** Render a supervisor step's ≤2000-char output preview for humans. Always
 *  returns something readable — dedicated view → heuristic fallback. */
function unwrapEnvelope(p: unknown): Record<string, unknown> | null {
  if (!isRecord(p)) return null;
  if (isRecord(p.data) && isRecord(p.data.file)) {
    return p.data as Record<string, unknown>;
  }
  return p;
}

function unwrapMarkdown(p: unknown): string | null {
  if (!isRecord(p)) return null;
  if (typeof p.markdown === "string") return p.markdown;
  if (isRecord(p.data) && typeof p.data.markdown === "string") return p.data.markdown;
  return null;
}

export function renderStepReport(tool: string, output: string): ReactNode {
  const parsed = parseMaybeJson(output);
  const fn = registry[tool];
  if (fn) {
    try {
      const view = fn(parsed, output);
      if (view != null) return view;
    } catch {
      // fall through to the heuristic view
    }
  }
  return <FallbackView output={output} />;
}
