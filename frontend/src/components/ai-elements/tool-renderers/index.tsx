import type { ReactNode } from "react";

import { Icon } from "@/components/shared/icon";

import { cards } from "./shared";
import { renderBibleVerse, renderQuran, renderPoem, renderDefinition } from "./typographic";
import { renderWeather, renderForecast } from "./weather";
import { renderMedia } from "./media";
import { renderCurrency, renderCryptoPrice, renderStockQuote, renderTicker24, chart, twelveSeries, klinesSeries, tiingoSeries, binanceKlineSeries, renderBinanceDepth, renderBinanceTa, renderMarketStructure, renderBinanceBalances, renderBinanceOpenOrders, renderBinanceFuturesPositions, renderMexcFuturesPositions, renderBinanceFuturesRiskAudit, renderBinanceFuturesAuditData, renderCryptoScreener, renderCryptoScreenerData, renderFundingArb } from "./finance";
import { jikanCards, mealCards, drinkCards, bookCards, repoCards, paperCards, quakeCards, flightStateCards, recentFlightCards, renderSpacexLaunch, spacexList } from "./cards";
import { renderGeocode, renderIpLocation, renderIss } from "./geo";
import { renderConnectorTools } from "./connector";
import { renderDeskData } from "./desk";
import { renderWebSearch, renderWebSearchSuggest } from "./search";
import { renderDataFetch, renderDataSchema, renderDataQuery, renderDataTa, renderDataChart, renderDataTables, renderDataImport } from "./data";
import { renderKnowledgeSearch } from "./knowledge";
import { renderOfficeDocument } from "./artifacts";
import { renderCliRun } from "./terminal";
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
} from "./accounting";
import { renderSecurityModules, renderSecurityScan } from "./security";
import { renderScoutLeads, renderScoutVerifyEmail } from "./scout";
import { renderCivitaiImage, renderCivitaiWorkflow, renderCivitaiSubmit } from "./media-generation";
import { renderMediaAnimation } from "./media-animation";
import { renderMedia3d } from "./media-3d";
import { renderMedia3dModel } from "./media-3d-model";
import { renderMediaLevel } from "./media-level";
import { renderMediaMesh } from "./media-mesh";
import { renderMediaVector } from "./media-vector";
import { renderMediaWorld } from "./media-world";
import { renderMediaRig } from "./media-rig";
import { renderMediaVideo } from "./media-video";
import { renderMediaCaptions } from "./media-captions";
import { renderMediaEdit } from "./media-edit";
import { renderMediaCutout } from "./media-cutout";
import { renderMediaEnhance } from "./media-enhance";
import { renderMediaIsolate } from "./media-isolate";
import { renderMediaTitle } from "./media-title";
import { renderMediaChroma, renderMediaDenoise } from "./media-fx";
import { renderMediaStoryboard } from "./media-storyboard";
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
} from "./computer";
import { renderSpeechAudio } from "./speech";
import { renderNeurosploitAudit } from "./neurosploit";
import {
  renderCodeAsk,
  renderCodeAstEdit,
  renderCodeAstGrep,
  renderCodeCheckpoint,
  renderCodeRewind,
  renderCodeEdit,
  renderCodeGlob,
  renderCodeGrep,
  renderCodeOutline,
  renderCodeRead,
  renderCodeShell,
  renderCodeSubagent,
  renderCodeTodo,
  renderCodeWrite,
} from "@/features/workbench/components/tool-views/code-views";
import {
  renderVibeKill,
  renderVibeList,
  renderVibeSend,
  renderVibeSpawn,
  renderVibeWait,
} from "@/features/workbench/components/tool-views/vibe-views";

// ---------------------------------------------------------------------------
// registry
// ---------------------------------------------------------------------------

type ToolRenderer = (output: unknown) => ReactNode;

// The memory tier (memory_search / memory_graph_search / memory_save /
// memory_forget) has no card here on purpose: it renders in the step registry
// (features/workbench/components/tool-views), which is the surface results
// actually reach — the deliverable viewer, not a chat transcript.

const registry: Record<string, ToolRenderer> = {
  cli_run: renderCliRun,
  web_search: renderWebSearch,
  web_search_suggest: renderWebSearchSuggest,
  data_fetch: renderDataFetch,
  data_schema: renderDataSchema,
  data_query: renderDataQuery,
  data_ta: renderDataTa,
  data_chart: renderDataChart,
  data_chart_nl: renderDataChart, // NL variant: AnswerArtifact with the chart envelope in context.chart
  data_tables: renderDataTables,
  data_import: renderDataImport,
  knowledge_search: renderKnowledgeSearch,
  office_create_document: renderOfficeDocument,
  office_edit_document: renderOfficeDocument,
  pdf_create_from_markdown: renderOfficeDocument,
  connector_list_tools: renderConnectorTools,
  connector_find_tools: renderConnectorTools,
  get_bible_verse: renderBibleVerse,
  get_quran_ayah: renderQuran,
  get_quran_surah: renderQuran,
  get_quran_juz: renderQuran,
  get_random_poem: renderPoem,
  search_poems_by_title: renderPoem,
  search_poems_by_author: renderPoem,
  define_word: renderDefinition,
  get_weather: renderWeather,
  get_weather_forecast: renderForecast,
  search_photos: renderMedia,
  get_curated_photos: renderMedia,
  search_videos: renderMedia,
  currency_exchange: renderCurrency,
  get_crypto_price: renderCryptoPrice,
  get_stock_quote: renderStockQuote,
  search_anime: (o) => cards(jikanCards(o)),
  get_top_anime: (o) => cards(jikanCards(o)),
  get_seasonal_anime: (o) => cards(jikanCards(o)),
  search_manga: (o) => cards(jikanCards(o)),
  get_top_manga: (o) => cards(jikanCards(o)),
  search_recipe: (o) => cards(mealCards(o)),
  get_recipes_by_ingredient: (o) => cards(mealCards(o)),
  search_cocktail: (o) => cards(drinkCards(o)),
  get_cocktails_by_ingredient: (o) => cards(drinkCards(o)),
  search_books: (o) => cards(bookCards(o)),
  search_github_repos: (o) => cards(repoCards(o)),
  search_papers: (o) => cards(paperCards(o)),
  get_stock_history: (o) => chart(twelveSeries(o, "close")),
  get_forex_history: (o) => chart(tiingoSeries(o)),
  get_crypto_klines: (o) => chart(klinesSeries(o)),
  ta_rsi: (o) => chart(twelveSeries(o, "rsi"), "RSI"),
  ta_sma: (o) => chart(twelveSeries(o, "sma"), "SMA"),
  ta_ema: (o) => chart(twelveSeries(o, "ema"), "EMA"),
  ta_macd: (o) => chart(twelveSeries(o, "macd"), "MACD"),
  ta_bbands: (o) => chart(twelveSeries(o, "middle_band"), "BBANDS (mid)"),
  get_crypto_ticker_24hr: renderTicker24,
  crypto_price: renderTicker24,
  crypto_depth: renderBinanceDepth,
  crypto_klines: (o) => chart(binanceKlineSeries(o)),
  crypto_ta_analyze: renderBinanceTa,
  crypto_market_structure: renderMarketStructure,
  crypto_balances: renderBinanceBalances,
  crypto_open_orders: renderBinanceOpenOrders,
  binance_futures_positions: renderBinanceFuturesPositions,
  mexc_futures_positions: renderMexcFuturesPositions,
  binance_futures_risk_audit: renderBinanceFuturesRiskAudit,
  binance_coinm_risk_audit: renderBinanceFuturesRiskAudit,
  binance_futures_audit_data: renderBinanceFuturesAuditData,
  mexc_futures_risk_audit: renderBinanceFuturesRiskAudit,
  mexc_futures_audit_data: renderBinanceFuturesAuditData,
  venue_fills_import: renderVenueFillsImport,
  mexc_futures_fill_sync: renderMexcFuturesFillSync,
  crypto_futures_trade_stats: renderCryptoFuturesTradeStats,
  trading_pnl_by_symbol: renderTradingPnlBySymbol,
  trading_fee_summary: renderTradingFeeSummary,
  ledger_integrity_check: renderLedgerIntegrityCheck,
  ledger_list_transactions: renderLedgerListTransactions,
  ledger_trial_balance: renderLedgerTrialBalance,
  ledger_balance_sheet: renderLedgerBalanceSheet,
  ledger_income_statement: renderLedgerIncomeStatement,
  ledger_cash_flow: renderLedgerCashFlow,
  invoice_list: renderInvoiceList,
  books_auto_sync: renderBooksAutoSync,
  reconcile_run: renderReconciliationReport,
  reconcile_csv: renderReconciliationReport,
  crypto_screener: renderCryptoScreener,
  crypto_screener_data: renderCryptoScreenerData,
  crypto_funding_arb: renderFundingArb,
  desk_data: renderDeskData,
  security_scan: renderSecurityScan,
  security_recon: renderSecurityScan,
  security_subdomains: renderSecurityScan,
  security_modules: renderSecurityModules,
  neurosploit_audit: renderNeurosploitAudit,
  scout_leads: renderScoutLeads,
  scout_verify_email: renderScoutVerifyEmail,
  media_generate_image: renderCivitaiImage,
  media_video_fetch: renderCivitaiWorkflow,
  media_music_fetch: renderCivitaiWorkflow,
  media_model3d_fetch: renderCivitaiWorkflow,
  media_video_submit: renderCivitaiSubmit,
  media_music_submit: renderCivitaiSubmit,
  media_model3d_submit: renderCivitaiSubmit,
  media_animation_render: renderMediaAnimation,
  media_3d_render: renderMedia3d,
  media_3d_model: renderMedia3dModel,
  media_level_design: renderMediaLevel,
  media_mesh_optimize: renderMediaMesh,
  media_vector_draw: renderMediaVector,
  media_world_generate: renderMediaWorld,
  media_rig_animate: renderMediaRig,
  media_storyboard: renderMediaStoryboard,
  media_video_render: renderMediaVideo,
  media_edit: renderMediaEdit,
  media_caption: renderMediaCaptions,
  media_cutout: renderMediaCutout,
  media_enhance: renderMediaEnhance,
  media_isolate: renderMediaIsolate,
  media_title: renderMediaTitle,
  media_chroma_key: renderMediaChroma,
  media_denoise: renderMediaDenoise,
  // computer use — the builtin.computer lane (agent-desktop accessibility
  // engines; one view file, two registrations)
  computer_snapshot: renderComputerSnapshot,
  computer_find: renderComputerFind,
  computer_wait: renderComputerWait,
  computer_launch: renderComputerLaunch,
  computer_close_app: renderComputerAction,
  computer_click: renderComputerAction,
  computer_type: renderComputerAction,
  computer_set_value: renderComputerAction,
  computer_form_action: renderComputerAction,
  computer_key: renderComputerAction,
  computer_scroll: renderComputerAction,
  computer_focus_window: renderComputerAction,
  computer_window: renderComputerAction,
  computer_hover: renderComputerAction,
  computer_list_apps: renderComputerApps,
  computer_list_windows: renderComputerWindows,
  computer_list_displays: renderComputerDisplays,
  computer_list_notifications: renderComputerNotifications,
  computer_dismiss_notification: renderComputerNotifications,
  computer_dismiss_all_notifications: renderComputerNotifications,
  computer_status: renderComputerStatus,
  computer_permissions: renderComputerPermissions,
  computer_clipboard_get: renderComputerClipboard,
  computer_clipboard_set: renderComputerClipboard,
  computer_clipboard_clear: renderComputerClipboard,
  speech_synthesize: renderSpeechAudio,
  // vibe coding — code-tools envelopes (same implementation as the workbench
  // registry; one view file, two registrations)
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
  vibe_spawn: renderVibeSpawn,
  vibe_send: renderVibeSend,
  vibe_list: renderVibeList,
  vibe_wait: renderVibeWait,
  vibe_kill: renderVibeKill,
  geocode: renderGeocode,
  get_ip_location: renderIpLocation,
  get_iss_position: renderIss,
  get_recent_earthquakes: (o) => cards(quakeCards(o)),
  get_earthquakes_by_region: (o) => cards(quakeCards(o)),
  get_significant_earthquakes: (o) => cards(quakeCards(o)),
  get_flights_in_area: (o) => cards(flightStateCards(o)),
  get_recent_flights: (o) => cards(recentFlightCards(o)),
  get_spacex_latest_launch: renderSpacexLaunch,
  get_spacex_rockets: (o) => cards(spacexList(o)),
  get_spacex_upcoming_launches: (o) => cards(spacexList(o)),
};

/**
 * Render a custom body for a tool's output, or `null` if the tool has no
 * custom renderer or the output shape doesn't match (caller falls back to the
 * generic JSON <ToolOutput>). `toolName` is the bare name without the `tool-`
 * prefix (e.g. "get_bible_verse").
 */
export function renderToolOutput(toolName: string, output: unknown): ReactNode {
  const fn = registry[toolName];
  if (!fn) return null;
  try {
    return fn(output);
  } catch {
    return null;
  }
}

// ---------------------------------------------------------------------------
// category icons
// ---------------------------------------------------------------------------

type IconName = string;

/** Ordered [predicate, icon] — first match wins. Keeps new tools covered. */
const iconRules: Array<[(name: string) => boolean, IconName]> = [
  [(n) => n.startsWith("security_"), "shield"],
  [(n) => n.startsWith("neurosploit"), "shield"],
  [(n) => n.startsWith("scout_"), "search"],
  [(n) => n.startsWith("computer_"), "monitor"],
  [(n) => n.startsWith("media_"), "sparkles"],
  [(n) => /^data_/.test(n), "bar-chart-3"],
  [(n) => /web_search|^search$/.test(n), "search"],
  [(n) => n.startsWith("browser_"), "globe"],
  [
    (n) =>
      /crypto|stock|forex|currency|binance|_rsi|_macd|_sma|_ema|bbands|financials|fundamentals/.test(
        n
      ),
    "dollar-sign",
  ],
  [(n) => /weather|geocode|sun_times|ip_location|iss_|time_in/.test(n), "cloud-sun"],
  [(n) => /news|headlines/.test(n), "newspaper"],
  [(n) => /competition|team|match|scorers|person_info/.test(n), "trophy"],
  [
    (n) =>
      /anime|manga|artist|album|photos|videos|tv_show|tv_schedule|book|poem|recommendations/.test(
        n
      ),
    "clapperboard",
  ],
  [(n) => /food|recipe|cocktail/.test(n), "utensils-crossed"],
  [(n) => /pokemon/.test(n), "gamepad-2"],
  [(n) => /earthquake|flights|spacex/.test(n), "satellite"],
  [(n) => /bible|quran|on_this_day/.test(n), "book-marked"],
  [
    (n) =>
      /wikipedia|country|define_word|papers|holidays|fruit|github|calculate/.test(n),
    "book-open",
  ],
  [
    (n) => /joke|email|trivia|star_wars|deck|cards|chuck/.test(n),
    "sparkles",
  ],
  [(n) => /ocr|translate|summariz|sentiment|speech|sql|detect|generate_image/.test(n), "wand-sparkles"],
];

/**
 * Pick a lucide icon for a tool by category, for use as the `icon` prop of
 * <ToolHeader>. Falls back to a wrench for unknown tools.
 */
export function toolIcon({
  toolName,
  className,
}: {
  toolName: string;
  className?: string;
}): ReactNode {
  const name = iconRules.find(([test]) => test(toolName))?.[1] ?? "wrench";
  return <Icon name={name} className={className} />;
}
