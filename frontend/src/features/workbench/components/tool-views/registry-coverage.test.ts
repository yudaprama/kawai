import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { renderStepReport } from "@/features/workbench/components/tool-views";
import {
  renderCodeAstGrep,
  renderCodeEdit,
  renderCodeAsk,
  renderCodeCheckpoint,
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
import { renderVibeKill, renderVibeSpawn } from "./vibe-views";
import { MemoryForgottenView, MemorySavedView } from "./memory-views";
import { renderToolOutput } from "@/components/ai-elements/tool-renderers";

import { renderMexcFuturesFillSync, renderVenueFillsImport } from "@/components/ai-elements/tool-renderers/accounting";
import { renderDataFetch } from "@/components/ai-elements/tool-renderers/data";
import { renderSecurityScan } from "@/components/ai-elements/tool-renderers/security";
import { renderScoutLeads, renderScoutVerifyEmail } from "@/components/ai-elements/tool-renderers/scout";
import { renderNeurosploitAudit } from "@/components/ai-elements/tool-renderers/neurosploit";
import {
  renderCivitaiImage,
  renderCivitaiWorkflow,
  renderCivitaiSubmit,
} from "@/components/ai-elements/tool-renderers/media-generation";
import { renderMarketStructure, renderMexcFuturesPositions } from "@/components/ai-elements/tool-renderers/finance";
import { renderSpeechAudio } from "@/components/ai-elements/tool-renderers/speech";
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

/**
 * The registry gate: every tool kawai can dispatch in a plan must CLAIM its
 * output.
 *
 * Why this exists. A step whose output nobody renders falls back to
 * FallbackView — a flattened key/value block. That is invisible in CI unless
 * someone remembers to look, and it shipped three times: the tool existed, the
 * renderer existed, the unit tests passed, and the app still showed raw
 * output. So the check is deliberately structural — name in, card out — with
 * real tool payloads, rather than a count of registered views.
 *
 * `renderStepReport` returns null when no view claims the tool; FallbackView
 * then returns a KeyValueView, so "not null" means "something rendered it".
 * This cannot prove the card is pretty — it proves the pipeline is wired,
 * which is the failure that actually repeated.
 */

// Tool output shapes, verbatim from the Rust side.
const IMPORT_TRADES = {
  venue: "binance",
  scanned: 4,
  posted: 2,
  skipped_already_imported: 1,
  skipped_no_ledger_effect: 1,
  pnl_total: "15.25",
  fees_total: "0.8",
  posted_ids: ["bns_fapi_1"],
  posted_ids_truncated: false,
  wallet_account_ids: ["binance-wallet"],
};

const BOOKS_SYNC = {
  venue: "binance",
  books_sync: "ok",
  window_days: 30,
  scanned: 6,
  posted: 3,
  skipped_already_imported: 3,
  skipped_no_ledger_effect: 0,
  pnl_total: "15.25",
  fees_total: "0.8",
  posted_ids: ["bns_fapi_7"],
  wallet_account_ids: ["binance-wallet"],
};

const MEXC_FILL_SYNC = {
  kind: "mexc_fill_sync",
  venue: "mexc",
  window_days: 7,
  fetched: 12,
  written: 10,
  skipped_known: 2,
  symbols: ["BTC_USDT"],
  from_ms: 1735689600000,
  to_ms: 1736294400000,
};

const MEXC_FUTURES_POSITIONS = {
  kind: "futures_positions",
  venue: "mexc",
  market: "USDTM",
  synced: 2,
  totalUnrealizedPnl: 123.45,
  positions: [
    {
      venue: "mexc",
      market: "USDTM",
      symbol: "BTCUSDT",
      positionSide: "LONG",
      positionAmt: 0.5,
      entryPrice: 98000,
      markPrice: 98246.9,
      unRealizedProfit: 123.45,
      liquidationPrice: 91000,
      notional: 49123.45,
      marginAsset: "USDT",
      isolatedWallet: 0,
      adl: 2,
      updatedAt: "2026-10-19T00:00:00Z",
    },
  ],
  orders: [],
};

const TRADE_STATS = {
  market: "USDM",
  statistics: {
    trades: 3,
    wins: 2,
    losses: 1,
    breakevens: 0,
    winRate: 0.6666666666666666,
    avgWin: 40,
    avgLoss: -25,
    expectancy: 18.33,
    profitFactor: 1.6,
    largestWin: 50,
    totalRealizedPnl: 55.5,
    settlementCurrency: "USDT",
  },
  sync: "2 new fills",
};

const PNL_BY_SYMBOL = {
  rows: [
    { symbol: "BTCUSDT", realized_pnl: "25.5", commission: "0.5", volume: "500", fills: 1 },
    { symbol: "ETHUSDT", realized_pnl: "-10.25", commission: "0.3", volume: "500", fills: 1 },
  ],
  totals: { realized_pnl: "15.25", commission: "0.8", volume: "1000", fills: 2 },
};

const FEE_SUMMARY = {
  commission_total: "0.8",
  volume_total: "1000",
  rows: [{ symbol: "BTCUSDT", commission: "0.5", volume: "500" }],
  fills: 2,
};

const TRIAL_BALANCE = {
  kind: "trial_balance",
  as_of_date: "2026-10-31",
  balances: {
    cash: { account: { id: "cash", name: "Cash" }, debit_balance: "1500.5", credit_balance: null },
    sales: { account: { id: "sales", name: "Sales" }, debit_balance: null, credit_balance: "1500.5" },
  },
  total_debits: "1500.5",
  total_credits: "1500.5",
  is_balanced: true,
};

const BALANCE_SHEET = {
  kind: "balance_sheet",
  as_of_date: "2026-10-31",
  assets: [{ account: { id: "cash", name: "Cash" }, debit_balance: "1500.5" }],
  liabilities: [],
  equity: [{ account: { id: "net_income", name: "net_income" }, credit_balance: "1500.5" }],
  total_assets: "1500.5",
  total_liabilities: "0",
  total_equity: "1500.5",
  is_balanced: true,
};

const INCOME_STATEMENT = {
  kind: "income_statement",
  start_date: "2026-10-01",
  end_date: "2026-10-31",
  revenue: [{ account: { id: "sales", name: "Sales" }, credit_balance: "5000" }],
  expenses: [{ account: { id: "rent", name: "Rent" }, debit_balance: "2000" }],
  total_revenue: "5000",
  total_expenses: "2000",
  net_income: "3000",
};

const CASH_FLOW = {
  kind: "cash_flow",
  start_date: "2026-10-01",
  end_date: "2026-10-31",
  operating_activities: [{ description: "Cash sale", amount: "1500.50" }],
  investing_activities: [],
  financing_activities: [],
  net_operating_cash_flow: "1500.50",
  net_investing_cash_flow: "0",
  net_financing_cash_flow: "0",
};

const INTEGRITY = {
  kind: "integrity",
  as_of_date: "2026-10-31",
  is_valid: true,
  issues: [],
  trial_balance_total_debits: "1500.5",
  trial_balance_total_credits: "1500.5",
  balance_sheet_total_assets: "1500.5",
  balance_sheet_total_liabilities_equity: "1500.5",
};

const TRANSACTIONS = {
  count: 1,
  items: [
    {
      id: "bns_fapi_1",
      date: "2026-10-10",
      description: "Binance fapi BTCUSDT SELL fill",
      reference: null,
      entries: [
        { account_id: "binance-wallet", entry_type: "debit", amount: "25.5" },
        { account_id: "trading-gains", entry_type: "credit", amount: "25.5" },
      ],
    },
  ],
  pagination: { page: 1, page_size: 50, total_count: 1, total_pages: 1 },
};

const INVOICES = {
  count: 1,
  items: [
    {
      invoice_number: "INV/03/001",
      issue_date: "2026-10-10",
      taxable_value: "15000",
      cgst: "1350",
      sgst: "1350",
      igst: null,
      total: "17700",
    },
  ],
};

const RECONCILIATION = {
  kind: "reconciliation",
  period_start: "2026-10-01",
  period_end: "2026-10-31",
  external_source: { type: "bank", bank_name: "BCA" },
  account_ids: ["cash"],
  total_ledger_transactions: 12,
  total_external_transactions: 14,
  matched_count: 11,
  reconciliation_items: [{ status: "matched", ledger_id: "txn_1", external_id: "stmt-1", match_score: 1 }],
  summary: {
    ledger_balance: "1500.5",
    external_balance: "1498",
    difference: "2.5",
    match_rate: 0.78,
    confidence_score: 0.71,
  },
};

/** Every tool a plan can dispatch in the accounting wedge. */
const DISPATCHABLE: [string, unknown][] = [
  ["venue_fills_import", IMPORT_TRADES],
  ["books_auto_sync", BOOKS_SYNC],
  ["crypto_futures_trade_stats", TRADE_STATS],
  ["trading_pnl_by_symbol", PNL_BY_SYMBOL],
  ["trading_fee_summary", FEE_SUMMARY],
  ["ledger_trial_balance", TRIAL_BALANCE],
  ["ledger_balance_sheet", BALANCE_SHEET],
  ["ledger_income_statement", INCOME_STATEMENT],
  ["ledger_cash_flow", CASH_FLOW],
  ["ledger_integrity_check", INTEGRITY],
  ["ledger_list_transactions", TRANSACTIONS],
  ["invoice_list", INVOICES],
  ["mexc_futures_fill_sync", MEXC_FILL_SYNC],
  ["mexc_futures_positions", MEXC_FUTURES_POSITIONS],
  ["reconcile_run", RECONCILIATION],
  ["reconcile_csv", RECONCILIATION],
];

describe("dispatch gate: every accounting tool claims its output", () => {
  it.each(DISPATCHABLE)("%s renders a card, never the fallback", (tool, payload) => {
    const node = renderStepReport(tool, JSON.stringify(payload));
    expect(node, `${tool} fell through to the generic fallback`).not.toBeNull();
  });

  it("no envelope: a wrapped report payload is refused, not half-rendered", () => {
    // Guards the regression that motivated the flat-kind standard — an
    // enveloped payload used to render as a key/value block instead of a card.
    const node = renderStepReport("ledger_trial_balance", JSON.stringify({ report: TRIAL_BALANCE }));
    expect(JSON.stringify(node)).not.toContain("Trial balance");
  });

  it("venue_fills_import renders through the chat registry too", () => {
    // The tool-renderers registry (chat inspector) must not drift from the
    // canvas registry; importing the renderer directly keeps both honest.
    expect(renderVenueFillsImport(IMPORT_TRADES)).not.toBeNull();
  });

  it("mexc_futures_fill_sync renders through the chat registry too", () => {
    // Same anti-drift check as the ledger import: the chat inspector registry
    // and the canvas registry must both claim the tool.
    expect(renderMexcFuturesFillSync(MEXC_FILL_SYNC)).not.toBeNull();
  });

  it("mexc_futures_positions renders through the chat registry too", () => {
    // Same anti-drift check as the fill sync: the chat inspector registry and
    // the canvas registry must both claim the tool.
    expect(renderMexcFuturesPositions(MEXC_FUTURES_POSITIONS)).not.toBeNull();
  });
});

/** crypto_market_structure output, verbatim from the Rust tool's payload
 * builder (a 9-bar fixture: ATR/ER still in warmup, so both are null). */
const MARKET_STRUCTURE = {
  atr: null,
  candles: 9,
  er: null,
  kind: "market_structure",
  last_break: { bars_ago: 2, direction: "up", level: 12.0 },
  last_close: 12.25,
  levels: [
    { distance_pct: -26.53, last_touch_age: 3, price: 9.0, side: "support", touches: 2 },
    { distance_pct: -2.04, last_touch_age: 4, price: 12.0, side: "resistance", touches: 2 },
    { distance_pct: -18.37, last_touch_age: 1, price: 10.0, side: "support", touches: 1 },
    { distance_pct: 10.2, last_touch_age: 2, price: 13.5, side: "resistance", touches: 1 },
  ],
  skipped: [
    { have: 9, name: "atr", need: 15 },
    { have: 9, name: "er", need: 15 },
  ],
  swings: [
    { age: 1, bar: 7, kind: "low", price: 10.0 },
    { age: 2, bar: 6, kind: "high", price: 13.5 },
  ],
  symbol: { half_width: 1, interval: "4h", symbol: "BTCUSDT" },
  trend: "bullish",
};

describe("dispatch gate: market structure claims its output", () => {
  it("renders a card through the step registry", () => {
    const node = renderStepReport("crypto_market_structure", JSON.stringify(MARKET_STRUCTURE));
    expect(node).not.toBeNull();
    expect(JSON.stringify(node)).toContain("Last break");
  });

  it("renders through the chat registry too", () => {
    expect(renderMarketStructure(MARKET_STRUCTURE)).not.toBeNull();
  });

  it("refuses a foreign payload instead of half-rendering it", () => {
    expect(renderMarketStructure({ kind: "audit_data", last_close: 1 })).toBeNull();
  });
});

/** security_scan output, verbatim from the security-tools envelope builder
 * (findings are the Rust tool's camelCase projection of lonkero's
 * Vulnerability). */
const SECURITY_SCAN = {
  kind: "security_scan",
  target: "https://example.com/search",
  categories: ["xss"],
  modules: ["proof_xss_scanner", "reflection_xss_scanner", "xss_scanner", "dom_xss_scanner"],
  findings: [
    {
      vulnType: "Cross-Site Scripting (XSS)",
      severity: "HIGH",
      confidence: "HIGH",
      category: "Injection",
      url: "https://example.com/search",
      parameter: "q",
      payload: "<img src=x onerror=alert(1)>",
      description: "Payload reflected in HTML body without encoding.",
      evidence: "<img src=x onerror=alert(1)>",
      cwe: "CWE-79",
      cvss: 7.1,
      verified: true,
      falsePositive: false,
      remediation: "Context-encode user input before reflection.",
    },
  ],
  testsRun: 12,
  durationSeconds: 3.2,
  earlyTerminated: false,
  terminationReason: null,
  scannerVersion: "3.7.3",
};

const SECURITY_MODULES = {
  kind: "security_modules",
  categories: [
    {
      id: "xss",
      description: "Cross-site scripting: proof-based, reflection, DOM XSS",
      modules: ["proof_xss_scanner", "reflection_xss_scanner", "xss_scanner", "dom_xss_scanner"],
      forceMaximumIntensity: false,
    },
    {
      id: "waf_bypass",
      description: "WAF bypass probing (always runs at maximum intensity)",
      modules: ["waf_bypass"],
      forceMaximumIntensity: true,
    },
  ],
  reconModules: ["http_headers", "ssl_checker"],
  crawlModules: ["endpoint_discovery"],
  subdomainModules: ["dns_enum"],
  frameworkNote: 'category "framework" takes a framework arg',
};

describe("dispatch gate: security tools claim their output", () => {
  it.each([
    ["security_scan", SECURITY_SCAN],
    ["security_recon", { ...SECURITY_SCAN, kind: "security_recon", categories: [] }],
    ["security_subdomains", { ...SECURITY_SCAN, kind: "security_subdomains", categories: [] }],
  ])("%s renders a card, never the fallback", (tool, payload) => {
    const node = renderStepReport(tool, JSON.stringify(payload));
    expect(node, `${tool} fell through to the generic fallback`).not.toBeNull();
  });

  it("security_modules renders the category catalog", () => {
    const node = renderStepReport("security_modules", JSON.stringify(SECURITY_MODULES));
    expect(node).not.toBeNull();
    expect(JSON.stringify(node)).toContain("waf_bypass");
  });

  it("security_scan renders through the chat registry too", () => {
    expect(renderSecurityScan(SECURITY_SCAN)).not.toBeNull();
  });

  it("refuses a foreign payload instead of half-rendering it", () => {
    expect(renderSecurityScan({ kind: "audit_data", target: "x" })).toBeNull();
  });
});

/** scout_leads output, verbatim from the envelope contract in
 * crates/toolsets/scout-tools/src/tools.rs (flat kind-tagged JSON; lead keys
 * are the engine's snake_case Lead dicts). */
const SCOUT_LEADS = {
  kind: "scout_leads",
  platform: "github",
  requested: 2,
  scraped: 2,
  notFound: [],
  failed: [],
  enriched: 2,
  enrich: true,
  partial: false,
  note: null,
  leads: [
    {
      platform: "github",
      username: "torvalds",
      full_name: "Linus Torvalds",
      follower_count: 200000,
      bio: "creator of Linux and Git",
      website: "https://github.com/torvalds",
      email: "",
      lead_score: 25,
    },
    {
      platform: "github",
      username: "yudaprama",
      full_name: "Yuda Prama",
      follower_count: 120,
      bio: "building kawai — AI agents app",
      website: "https://kawai.pro",
      email: "yuda@kawai.pro",
      email_source: "bio",
      email_score: 100,
      email_reachable: "safe",
      email_disposable: false,
      email_role: false,
      lead_score: 75,
    },
  ],
  durationMs: 5210,
};

/** scout_verify_email output, verbatim from kawai-email-verify's flat
 * EmailCheckResult + the tool's kind tag. */
const SCOUT_EMAIL = {
  kind: "scout_email_check",
  email: "yuda@kawai.pro",
  isReachable: "safe",
  syntaxValid: true,
  domain: "kawai.pro",
  username: "yuda",
  normalizedEmail: "yuda@kawai.pro",
  suggestion: null,
  acceptsMail: true,
  mxHosts: ["route1.mx.cloudflare.net.", "route2.mx.cloudflare.net."],
  isDisposable: false,
  isRoleAccount: false,
  canConnectSmtp: true,
  isDeliverable: true,
  isCatchAll: false,
  isDisabled: false,
  hasFullInbox: false,
  smtpError: null,
  durationMs: 5464,
};

describe("dispatch gate: scout tools claim their output", () => {
  it.each([
    ["scout_leads", SCOUT_LEADS],
    ["scout_verify_email", SCOUT_EMAIL],
  ])("%s renders a card, never the fallback", (tool, payload) => {
    const node = renderStepReport(tool, JSON.stringify(payload));
    expect(node, `${tool} fell through to the generic fallback`).not.toBeNull();
  });

  it("scout_leads renders through the chat registry too", () => {
    expect(renderScoutLeads(SCOUT_LEADS)).not.toBeNull();
  });

  it("scout_verify_email renders through the chat registry too", () => {
    expect(renderScoutVerifyEmail(SCOUT_EMAIL)).not.toBeNull();
  });

  it("refuses a foreign payload instead of half-rendering it", () => {
    expect(renderScoutLeads({ kind: "audit_data", leads: [] })).toBeNull();
    expect(renderScoutVerifyEmail({ kind: "scout_leads", email: "x" })).toBeNull();
  });
});

/** neurosploit_audit output, verbatim from the envelope contract in
 * PLAN-neurosploit.md §6 — the flat kind-tagged JSON the harness agent tool
 * emits on its terminal `result` event. */
const NEUROSPLOIT_AUDIT = {
  kind: "neurosploit_audit",
  target: "https://example.com",
  timedOut: false,
  resumable: false,
  offline: false,
  workdir: "/Users/dev/.kawai/neurosploit/run-1",
  durationMs: 1540000,
  summary: { confirmed: 1, needsReview: 1, total: 2 },
  findings: [
    {
      title: "Reflected XSS in search parameter",
      severity: "high",
      confidence: 0.97,
      cwe: "CWE-79",
      cvss: "8.1",
      url: "https://example.com/search?q=<img%20src=x>",
      evidence: "<img src=x onerror=alert(1)> reflected without encoding.",
      impact: "Session hijack of a browsing user.",
      remediation: "Context-encode user input before reflection.",
      validated: true,
    },
    {
      title: "Missing Content-Security-Policy",
      severity: "low",
      confidence: 0.42,
      cwe: "CWE-693",
      cvss: "3.7",
      url: "https://example.com/",
      evidence: "No CSP header on the root document.",
      impact: "Raises the impact of any injected script.",
      remediation: "Deploy a restrictive CSP.",
      validated: false,
    },
  ],
  agentsRan: ["recon-agent"],
  usage: { calls: 14, input: 91200, output: 31200 },
  progress: ["notify: engagement started", "▶ recon-agent: probing /search"],
  truncated: false,
};

describe("dispatch gate: neurosploit_audit claims its output", () => {
  it("renders a card, never the fallback", () => {
    const node = renderStepReport("neurosploit_audit", JSON.stringify(NEUROSPLOIT_AUDIT));
    expect(node, "neurosploit_audit fell through to the generic fallback").not.toBeNull();
    expect(JSON.stringify(node)).toContain("Reflected XSS");
  });

  it("renders through the chat registry too", () => {
    expect(renderNeurosploitAudit(NEUROSPLOIT_AUDIT)).not.toBeNull();
  });

  it("shows the timed-out banner with the resumable workdir", () => {
    const node = renderNeurosploitAudit({ ...NEUROSPLOIT_AUDIT, timedOut: true, resumable: true });
    expect(node).not.toBeNull();
    // The banner is a custom component — assert its props, not flattened text.
    const banner = JSON.stringify(node).match(/"props":\{"workdir":"[^"]*","resumable":true/);
    expect(banner?.[0], "no resumable banner in the rendered tree").toBeTruthy();
    expect(banner?.[0]).toContain("run-1");
  });

  it("refuses a foreign payload instead of half-rendering it", () => {
    expect(renderNeurosploitAudit({ kind: "security_scan", target: "x", findings: [] })).toBeNull();
  });
});

/** data_fetch output, verbatim from `DataFetchTool::call` — the crypto TA
 * chain entry whose step output used to fall through to the generic fallback. */
const DATA_FETCH = {
  kind: "data",
  fileId: "doc3",
  filename: "btcusdt-1d-1735689600.csv",
  symbol: "BTCUSDT",
  interval: "1d",
  periodsPerYear: 365,
  rows: 200,
  bytes: 21504,
  columns: ["timestamp", "open", "high", "low", "close", "volume"],
  nextStep: 'run data_ta on fileId (timestamp="timestamp", close="close")',
};

describe("dispatch gate: data_fetch claims its output", () => {
  it("data_fetch renders a card, never the fallback", () => {
    const node = renderStepReport("data_fetch", JSON.stringify(DATA_FETCH));
    expect(node, "data_fetch fell through to the generic fallback").not.toBeNull();
    expect(JSON.stringify(node)).toContain("BTCUSDT");
  });

  it("refuses a foreign kind instead of half-rendering it", () => {
    expect(renderDataFetch({ ...DATA_FETCH, kind: "ta" })).toBeNull();
  });
});

/** Media-generation envelopes, verbatim field names from
 * `src-tauri/src/logic/civitai_tools.rs` (files are api-types `Saved*`,
 * camelCase serde). The image fixture uses the registry's default txt2img
 * ecosystem ("anima" — first of ALL_IMAGE_ECOSYSTEMS) and the tool's
 * `civitai-{ecosystem}-{uuidish}-{i}.{ext}` name. */
const CIVITAI_IMAGE = {
  kind: "media_image",
  lane: "image",
  ecosystem: "anima",
  workflow: "txt2img",
  files: [{ fileId: "doc_a1b2c3", name: "civitai-anima-a1b2c3d4-1.png" }],
  buzz: 12.9,
  tokens: 30960,
  note: "Stored in the Library — reference it in a document with kawai-file://<fileId>.",
};

const CIVITAI_VIDEO_RUNNING = {
  kind: "media_video",
  lane: "video",
  workflowId: "wf-123",
  status: "queued",
  queuePosition: 2,
  note: "Still running — call media_video_fetch again with the same workflowId once the job finishes.",
};

const CIVITAI_VIDEO_DONE = {
  kind: "media_video",
  lane: "video",
  workflowId: "wf-123",
  files: [
    {
      fileId: "doc_v1",
      name: "civitai-minimax-7c9d2e-1.mp4",
      thumbnailFileId: "doc_v1t",
      additional: [],
    },
  ],
  note: "Stored in the Library — reference it in a document with kawai-file://<fileId>.",
};

const CIVITAI_MUSIC_DONE = {
  kind: "media_music",
  lane: "music",
  workflowId: "wf-9",
  files: [{ fileId: "doc_m1", name: "civitai-minimax-music3-11aa22-1.mp3" }],
  note: "Stored in the Library — reference it in a document with kawai-file://<fileId>.",
};

const CIVITAI_MODEL3D_DONE = {
  kind: "media_model3d",
  lane: "3D model",
  workflowId: "wf-42",
  files: [
    {
      fileId: "doc_g1",
      name: "civitai-hunyuan3d-2f3e4d-1.glb",
      fbxFileId: "doc_g2",
      previewFileId: "doc_g3",
      additional: [],
    },
  ],
  note: "Stored in the Library — the primary fileId is the model, fbxFileId/previewFileId its twins.",
};

const CIVITAI_MUSIC_SUBMIT = {
  kind: "media_music_submit",
  lane: "music",
  workflowId: "wf-9",
  jobId: "job-77",
  status: "submitted",
  note: "Call media_music_fetch with this workflowId to poll the job and store the track.",
};

describe("dispatch gate: civitai generation tools claim their output", () => {
  it.each([
    ["media_generate_image", CIVITAI_IMAGE],
    ["media_video_fetch", CIVITAI_VIDEO_DONE],
    ["media_video_fetch", CIVITAI_VIDEO_RUNNING],
    ["media_music_fetch", CIVITAI_MUSIC_DONE],
    ["media_model3d_fetch", CIVITAI_MODEL3D_DONE],
    ["media_video_submit", { ...CIVITAI_MUSIC_SUBMIT, kind: "media_video_submit", lane: "video" }],
    ["media_music_submit", CIVITAI_MUSIC_SUBMIT],
    ["media_model3d_submit", { ...CIVITAI_MUSIC_SUBMIT, kind: "media_model3d_submit", lane: "3D model" }],
  ])("%s renders a card, never the fallback", (tool, payload) => {
    const node = renderStepReport(tool, JSON.stringify(payload));
    expect(node, `${tool} fell through to the generic fallback`).not.toBeNull();
  });

  it("the still-running envelope shows the workflow handle", () => {
    const node = renderStepReport("media_video_fetch", JSON.stringify(CIVITAI_VIDEO_RUNNING));
    expect(JSON.stringify(node)).toContain("wf-123");
    expect(JSON.stringify(node)).toContain("queue position 2");
  });

  it("renders through the chat registry too", () => {
    expect(renderCivitaiImage(CIVITAI_IMAGE)).not.toBeNull();
    expect(renderCivitaiWorkflow(CIVITAI_VIDEO_DONE)).not.toBeNull();
    expect(renderCivitaiWorkflow(CIVITAI_VIDEO_RUNNING)).not.toBeNull();
    expect(renderCivitaiWorkflow(CIVITAI_MUSIC_DONE)).not.toBeNull();
    expect(renderCivitaiWorkflow(CIVITAI_MODEL3D_DONE)).not.toBeNull();
    expect(renderCivitaiSubmit(CIVITAI_MUSIC_SUBMIT)).not.toBeNull();
  });

  it("refuses a foreign payload instead of half-rendering it", () => {
    expect(renderCivitaiImage({ kind: "security_scan", files: [] })).toBeNull();
    expect(renderCivitaiWorkflow({ kind: "media_image", files: [] })).toBeNull();
    expect(renderCivitaiSubmit({ kind: "media_video", workflowId: "wf" })).toBeNull();
  });
});

/** `media_3d_render` envelope, verbatim from `src-tauri/src/logic/jolteon_tools.rs`
 * (the stills lane: Jolteon renders a scene or a stored `.glb` into the office
 * store and reports the oracle's verdict). */
const MEDIA_3D_OK = {
  kind: "media_3d",
  lane: "3d",
  engine: "Jolteon",
  fileId: "doc_3d01",
  fileName: "exeter_library.png",
  source: "file:doc_glb1",
  width: 1280,
  height: 720,
  resolution: "1280x720",
  elapsedMs: 412,
  ok: true,
  report:
    "OK [412.0ms cpu:fast] 1280x720 hash=c0ffee strict=PASS\ncam: pos=(2.60,-6.93,3.11) fov=40\nphoto: Y_p05=0.21 p50=0.44 p95=0.61",
  issues: [] as string[],
  script: 'import("/tmp/exeter_library.glb", as="hero")\nrender(engine="fast", res=(1280, 720))',
  sheets: [{ kind: "4view", fileId: "doc_3d01s", fileName: "exeter_library-4view.png" }],
  sheetError: null as string | null,
  note: "Gambar dan contact sheet 4view tersimpan di Library — sisipkan dengan kawai-file://doc_3d01 (sheet: kawai-file://doc_3d01s).",
};

const MEDIA_3D_NEEDS_ATTENTION = {
  ...MEDIA_3D_OK,
  fileId: "doc_3d02",
  fileName: "hero.png",
  source: "script",
  ok: false,
  issues: ["NOISE_OK: unconverged frame (noise_p95=0.176 > 0.100)"],
  note: "Gambar tetap tersimpan di Library, tapi oracle menandai 1 masalah — perbaiki `issues` pada script di bawah, lalu render ulang.",
};

describe("dispatch gate: media_3d_render claims its still", () => {
  it("renders a card, never the fallback", () => {
    const node = renderStepReport("media_3d_render", JSON.stringify(MEDIA_3D_OK));
    expect(node, "media_3d_render fell through to the generic fallback").not.toBeNull();
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("1280x720");
    expect(markup).toContain("exeter_library.png");
    expect(markup).toContain("3D model");
  });

  it("lists the contact sheet beside the still", () => {
    const node = renderStepReport("media_3d_render", JSON.stringify(MEDIA_3D_OK));
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("4-view sheet");
    expect(markup).toContain("doc_3d01s");
  });

  it("keeps the still when the sheet failed", () => {
    const node = renderStepReport(
      "media_3d_render",
      JSON.stringify({ ...MEDIA_3D_OK, sheets: [], sheetError: "contact sheet 4view: encode failed" }),
    );
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("exeter_library.png");
    expect(markup).toContain("contact sheet 4view: encode failed");
  });

  it("shows the oracle's repair signal when the frame needs attention", () => {
    const node = renderStepReport("media_3d_render", JSON.stringify(MEDIA_3D_NEEDS_ATTENTION));
    expect(node).not.toBeNull();
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("Needs attention");
    expect(markup).toContain("NOISE_OK");
  });

  it("renders through the chat registry too", () => {
    expect(renderToolOutput("media_3d_render", MEDIA_3D_OK)).not.toBeNull();
    expect(renderMedia3d(MEDIA_3D_OK)).not.toBeNull();
  });

  it("refuses a foreign payload instead of half-rendering it", () => {
    expect(renderMedia3d({ kind: "media_image", fileId: "doc_x" })).toBeNull();
    expect(renderMedia3d({ kind: "media_3d" })).toBeNull();
  });
});

/** `media_storyboard` envelope, verbatim from `src-tauri/src/logic/storyboard_tools.rs`
 * (the storyboard lane: an ordered shot list of posed Jolteon stills + Supertonic
 * narration clips, a resolved `motion` on a moving shot, plus the markdown index
 * document). */
const MEDIA_STORYBOARD_OK = {
  kind: "media_storyboard",
  lane: "story",
  fileId: "doc_sb0",
  fileName: "desa-storyboard.md",
  shots: [
    {
      name: "pembuka",
      narration: "Selamat pagi, warga desa. Hari kita mulai dengan kabar baik.",
      truncated: false,
      seconds: 3.1,
      posedAt: 0.5,
      imageFileId: "doc_sb1",
      imageFileName: "desa-01-pembuka.png",
      audioFileId: "doc_sb2",
      audioFileName: "desa-01-pembuka.wav",
      motion: {
        kind: "orbit",
        from: 22,
        to: 382,
        fileId: "doc_glb",
        azimuth: 22,
        elevation: 18,
      },
    },
    {
      name: "tutup",
      narration: "Terima kasih sudah menonton cerita hari ini.",
      truncated: true,
      seconds: 2.2,
      posedAt: 1.2,
      imageFileId: "doc_sb3",
      imageFileName: "desa-02-tutup.png",
      audioFileId: "doc_sb4",
      audioFileName: "desa-02-tutup.wav",
    },
    {
      name: "kenang",
      narration: "Gambar kenangan perlahan mendekat.",
      truncated: false,
      seconds: 1.8,
      imageFileId: "doc_sb5",
      imageFileName: "desa-03-kenang.png",
      audioFileId: "doc_sb6",
      audioFileName: "desa-03-kenang.wav",
      motion: {
        kind: "kenburns",
        from: 1.0,
        to: 1.2,
        fileId: "doc_sb5",
        azimuth: 22,
        elevation: 18,
      },
    },
  ],
  totalSeconds: 7.1,
  issues: ["shot-04: narration is empty"],
  ok: true,
  elapsedMs: 6210,
  note: "Storyboard 3 adegan (7.1 detik) tersimpan di Library — dokumen rangkuman: kawai-file://doc_sb0.",
};

describe("dispatch gate: media_storyboard claims its shot list", () => {
  it("renders a card, never the fallback", () => {
    const node = renderStepReport("media_storyboard", JSON.stringify(MEDIA_STORYBOARD_OK));
    expect(node, "media_storyboard fell through to the generic fallback").not.toBeNull();
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("desa-storyboard.md");
    expect(markup).toContain("3 shot");
    expect(markup).toContain("7.1s");
  });

  it("renders every shot with its pose time, narration, movement and cut marker", () => {
    const node = renderStepReport("media_storyboard", JSON.stringify(MEDIA_STORYBOARD_OK));
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("pembuka");
    expect(markup).toContain("orbit 22°→382°");
    expect(markup).toContain("pose 1.2s");
    expect(markup).toContain("kenburns 1.00×→1.20×");
    expect(markup).toContain("Selamat pagi, warga desa.");
    expect(markup).toContain("(dipotong)");
    expect(markup).toContain("shot-04: narration is empty");
  });

  it("renders through the chat registry too", () => {
    expect(renderToolOutput("media_storyboard", MEDIA_STORYBOARD_OK)).not.toBeNull();
    expect(renderMediaStoryboard(MEDIA_STORYBOARD_OK)).not.toBeNull();
  });

  it("refuses a foreign payload instead of half-rendering it", () => {
    expect(renderMediaStoryboard({ kind: "media_3d", fileId: "doc_x" })).toBeNull();
    expect(renderMediaStoryboard({ kind: "media_storyboard" })).toBeNull();
    expect(renderMediaStoryboard({ ...MEDIA_STORYBOARD_OK, shots: [] })).not.toBeNull();
  });
});

/** `media_video` envelope, verbatim from `src-tauri/src/logic/video_tools.rs`
 * (the video lane: a storyboard manifest encoded into one MP4 — H.264 + AAC,
 * fast-start — with `motionShots` counting the sweeps that encoded and `issues`
 * naming a moving shot that fell back to its still). */
const MEDIA_VIDEO_OK = {
  kind: "media_video",
  lane: "video",
  fileId: "doc_v1",
  fileName: "kisah-desa.mp4",
  totalSeconds: 6.0,
  fps: 24,
  width: 1280,
  height: 720,
  sizeBytes: 278741,
  shots: 3,
  motionShots: 1,
  elapsedMs: 812,
  issues: ["shot 3/3: gerak butuh 120 frame, melewati batas 96 per shot — still dipakai"],
  note: "Video 3 shot (6.0 detik, 24 fps, 1 shot bergerak) tersimpan di Library — kawai-file://doc_v1.",
};

describe("dispatch gate: media_video_render claims its clip", () => {
  it("renders the video card with its timeline facts", () => {
    const node = renderStepReport("media_video_render", JSON.stringify(MEDIA_VIDEO_OK));
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("kisah-desa.mp4");
    expect(markup).toContain("3 shot");
    expect(markup).toContain("24 fps");
    expect(markup).toContain("1,280×720");
    expect(markup).toContain("272 KB");
    expect(markup).toContain("1 gerak");
    expect(markup).toContain("melewati batas 96 per shot");
  });

  it("renders through the chat registry too", () => {
    expect(renderToolOutput("media_video_render", MEDIA_VIDEO_OK)).not.toBeNull();
    expect(renderMediaVideo(MEDIA_VIDEO_OK)).not.toBeNull();
  });

  it("refuses a foreign payload instead of half-rendering it", () => {
    expect(renderMediaVideo({ kind: "media_storyboard", fileId: "doc_x" })).toBeNull();
    expect(renderMediaVideo({ kind: "media_video" })).toBeNull();
  });
});

/** `media_edit` envelope, verbatim from `src-tauri/src/logic/media_edit_tools.rs`
 * (the editing lane: Library clips rendered into one MP4 through the in-process
 * FFmpeg seam). */
const MEDIA_EDIT_OK = {
  kind: "media_edit",
  lane: "video",
  engine: "media-codec",
  fileId: "doc_v2",
  fileName: "cut.mp4",
  sizeBytes: 24576,
  width: 1280,
  height: 720,
  fps: 24,
  durationSecs: 3.5,
  clips: 2,
  audioClips: 1,
  resolution: "1280x720",
  elapsedMs: 512,
  note: "Video 2 klip (3.5 detik, 24 fps) tersimpan di Library — kawai-file://doc_v2.",
};

describe("dispatch gate: media_edit claims its edited clip", () => {
  it("renders the edit card with its timeline facts", () => {
    const node = renderStepReport("media_edit", JSON.stringify(MEDIA_EDIT_OK));
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("cut.mp4");
    expect(markup).toContain("2 klip");
    expect(markup).toContain("1 audio");
    expect(markup).toContain("3.5s");
    expect(markup).toContain("24 fps");
    expect(markup).toContain("1280x720");
    expect(markup).toContain("24 KB");
  });

  it("renders through the chat registry too", () => {
    expect(renderToolOutput("media_edit", MEDIA_EDIT_OK)).not.toBeNull();
    expect(renderMediaEdit(MEDIA_EDIT_OK)).not.toBeNull();
  });

  it("refuses a foreign payload instead of half-rendering it", () => {
    expect(renderMediaEdit({ kind: "media_video", fileId: "doc_x" })).toBeNull();
    expect(renderMediaEdit({ kind: "media_edit" })).toBeNull();
  });
});

/** `media_cutout` envelope, verbatim from
 * `src-tauri/examples/media_cutout_smoke.rs` (the still-image cutout lane: a
 * Library still becomes a transparent PNG through on-device MNN segmentation;
 * dimensions match the source, `foregroundFrac` is the subject's share at the
 * half-alpha cut). */
const MEDIA_CUTOUT_OK = {
  kind: "media_cutout",
  lane: "vision",
  engine: "mnn",
  fileId: "f97775757223923000-0001",
  fileName: "cutout-portrait-cutout.png",
  sizeBytes: 638261,
  width: 500,
  height: 656,
  foregroundFrac: 0.594359756097561,
  elapsedMs: 566,
  note: "Latar dihapus (500×656, 59% subjek) tersimpan di Library — kawai-file://f97775757223923000-0001",
};

describe("dispatch gate: media_cutout claims its transparent PNG", () => {
  it("renders the cutout card with its facts", () => {
    const node = renderStepReport("media_cutout", JSON.stringify(MEDIA_CUTOUT_OK));
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("cutout-portrait-cutout.png");
    expect(markup).toContain("500×656");
    expect(markup).toContain("623 KB");
    expect(markup).toContain("59% subjek");
    expect(markup).toContain("566 ms");
    expect(markup).toContain("Latar dihapus");
  });

  it("renders through the chat registry too", () => {
    expect(renderToolOutput("media_cutout", MEDIA_CUTOUT_OK)).not.toBeNull();
    expect(renderMediaCutout(MEDIA_CUTOUT_OK)).not.toBeNull();
  });

  it("refuses a foreign payload instead of half-rendering it", () => {
    expect(renderMediaCutout({ kind: "media_edit", fileId: "doc_x" })).toBeNull();
    expect(renderMediaCutout({ kind: "media_cutout" })).toBeNull();
  });
});

/** `media_enhance` envelope, verbatim from
 * `src-tauri/examples/media_enhance_smoke.rs` (the still-image enhance lane: a
 * Library still restored and enlarged through on-device MNN Real-ESRGAN,
 * tiled 256-px windows with a 16-px margin). */
const MEDIA_ENHANCE_OK = {
  kind: "media_enhance",
  lane: "vision",
  engine: "mnn",
  fileId: "f97789389428974000-0001",
  fileName: "cutout-portrait-enhanced.png",
  sizeBytes: 1754408,
  width: 1000,
  height: 1312,
  sourceWidth: 500,
  sourceHeight: 656,
  scale: 2.0,
  strength: 0.8,
  tiles: 6,
  elapsedMs: 5398,
  note: "Dipulihkan 500×656 → 1000×1312 (2.00×, kekuatan 80%, 6 ubin) tersimpan di Library — kawai-file://f97789389428974000-0001",
};

describe("dispatch gate: media_enhance claims its restoration", () => {
  it("renders the enhance card with its facts", () => {
    const node = renderStepReport("media_enhance", JSON.stringify(MEDIA_ENHANCE_OK));
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("cutout-portrait-enhanced.png");
    expect(markup).toContain("500×656 → 1,000×1,312");
    expect(markup).toContain("2×");
    expect(markup).toContain("80%");
    expect(markup).toContain("1,713 KB");
    expect(markup).toContain("6 ubin");
    expect(markup).toContain("Dipulihkan");
  });

  it("renders through the chat registry too", () => {
    expect(renderToolOutput("media_enhance", MEDIA_ENHANCE_OK)).not.toBeNull();
    expect(renderMediaEnhance(MEDIA_ENHANCE_OK)).not.toBeNull();
  });

  it("refuses a foreign payload instead of half-rendering it", () => {
    expect(renderMediaEnhance({ kind: "media_cutout", fileId: "doc_x" })).toBeNull();
    expect(renderMediaEnhance({ kind: "media_enhance" })).toBeNull();
  });
});

/** `media_isolate` envelope, verbatim from
 * `src-tauri/examples/media_isolate_smoke.rs` (the voice-isolation lane: a
 * Library clip split into vocals and accompaniment through the two Spleeter
 * MNN U-Nets; the stems add back up to the song). */
const MEDIA_ISOLATE_OK = {
  kind: "media_isolate",
  lane: "vision",
  engine: "mnn",
  vocalsFileId: "f97789704725426000-0001",
  vocalsFileName: "lagu-smoke-vocals.wav",
  accompanimentFileId: "f97789704725924000-0002",
  accompanimentFileName: "lagu-smoke-accompaniment.wav",
  durationSecs: 5.0,
  sampleRate: 44100,
  blocks: 1,
  elapsedMs: 4131,
  note: "Vokal dan akompanimen terpisah (5.0 detik, 44100 Hz, 1 blok) tersimpan di Library — kawai-file://f97789704725426000-0001 + kawai-file://f97789704725924000-0002",
};

describe("dispatch gate: media_isolate claims its stems", () => {
  it("renders both stems with their facts", () => {
    const node = renderStepReport("media_isolate", JSON.stringify(MEDIA_ISOLATE_OK));
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("lagu-smoke-vocals.wav");
    expect(markup).toContain("lagu-smoke-accompaniment.wav");
    expect(markup).toContain("Vokal");
    expect(markup).toContain("Akompanimen");
    expect(markup).toContain("5s");
    expect(markup).toContain("44.1 kHz");
    expect(markup).toContain("1 blok");
    expect(markup).toContain("terpisah");
  });

  it("renders through the chat registry too", () => {
    expect(renderToolOutput("media_isolate", MEDIA_ISOLATE_OK)).not.toBeNull();
    expect(renderMediaIsolate(MEDIA_ISOLATE_OK)).not.toBeNull();
  });

  it("refuses a foreign payload instead of half-rendering it", () => {
    expect(renderMediaIsolate({ kind: "media_cutout", fileId: "doc_x" })).toBeNull();
    expect(renderMediaIsolate({ kind: "media_isolate" })).toBeNull();
  });
});

/** `media_title` envelope, verbatim from
 * `src-tauri/examples/media_title_smoke.rs` (the title lane: words painted by
 * the vendored concat-text engine into a transparent PNG in the Library; the
 * canvas is the frame unless ink grows it, which `overscan` reports). */
const MEDIA_TITLE_OK = {
  kind: "media_title",
  lane: "text",
  engine: "concat-text",
  fileId: "f97791903339900000-0000",
  fileName: "Judul Besar.png",
  sizeBytes: 39085,
  width: 1280,
  height: 720,
  overscan: 1,
  blockWidth: 388,
  blockHeight: 94,
  elapsedMs: 267,
  note: "Judul “Judul Besar” tersimpan di Library — kawai-file://f97791903339900000-0000",
};

describe("dispatch gate: media_title claims its painted words", () => {
  it("renders the title card with its facts", () => {
    const node = renderStepReport("media_title", JSON.stringify(MEDIA_TITLE_OK));
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("Judul Besar.png");
    expect(markup).toContain("1,280×720");
    expect(markup).toContain("blok 388×94");
    expect(markup).toContain("38 KB");
    expect(markup).toContain("267 ms");
    expect(markup).toContain("tersimpan di Library");
  });

  it("renders through the chat registry too", () => {
    expect(renderToolOutput("media_title", MEDIA_TITLE_OK)).not.toBeNull();
    expect(renderMediaTitle(MEDIA_TITLE_OK)).not.toBeNull();
  });

  it("refuses a foreign payload instead of half-rendering it", () => {
    expect(renderMediaTitle({ kind: "media_cutout", fileId: "doc_x" })).toBeNull();
    expect(renderMediaTitle({ kind: "media_title" })).toBeNull();
  });
});

/** `media_chroma` and `media_denoise` envelopes from `logic/media_fx_tools.rs`
 * (the standalone chroma-key and audio-denoise lanes sharing concat-effects
 * definitions with the Timeline effects panel). */
const MEDIA_CHROMA_OK = {
  kind: "media_chroma",
  lane: "chroma",
  engine: "concat-effects",
  fileId: "doc_c1",
  fileName: "subject-chroma.png",
  sizeBytes: 20480,
  width: 1280,
  height: 720,
  foregroundFrac: 0.42,
  keyRgb: [0, 255, 0],
  elapsedMs: 34,
  note: "Kunci warna latar selesai.",
};

const MEDIA_DENOISE_OK = {
  kind: "media_denoise",
  lane: "audio",
  engine: "concat-effects",
  fileId: "doc_d1",
  fileName: "voice-denoised.wav",
  sizeBytes: 172044,
  durationSecs: 1.5,
  filter: "afftdn=nf=-25:nr=21",
  elapsedMs: 48,
  note: "Derau latar dibersihkan.",
};

describe("dispatch gate: media_chroma_key and media_denoise claim their results", () => {
  it("renders the chroma key card with its facts", () => {
    const node = renderStepReport("media_chroma_key", JSON.stringify(MEDIA_CHROMA_OK));
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("subject-chroma.png");
    expect(markup).toContain("1,280×720");
    expect(markup).toContain("42% subjek");
    expect(markup).toContain("key rgb(0,255,0)");
    expect(markup).toContain("34 ms");
  });

  it("renders the denoise card with its filter", () => {
    const node = renderStepReport("media_denoise", JSON.stringify(MEDIA_DENOISE_OK));
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("voice-denoised.wav");
    expect(markup).toContain("afftdn=nf=-25:nr=21");
    expect(markup).toContain("1.5s");
  });

  it("renders through the chat registry too", () => {
    expect(renderToolOutput("media_chroma_key", MEDIA_CHROMA_OK)).not.toBeNull();
    expect(renderToolOutput("media_denoise", MEDIA_DENOISE_OK)).not.toBeNull();
  });

  it("refuses a foreign payload instead of half-rendering it", () => {
    expect(renderMediaChroma({ kind: "media_denoise", fileId: "doc_x" })).toBeNull();
    expect(renderMediaChroma({ kind: "media_chroma" })).toBeNull();
    expect(renderMediaDenoise({ kind: "media_chroma", fileId: "doc_x" })).toBeNull();
    expect(renderMediaDenoise({ kind: "media_denoise" })).toBeNull();
  });
});

/** `media_captions` envelope, verbatim from
 * `src-tauri/src/logic/media_caption_tools.rs` (the captions lane: a Library
 * clip transcribed on-device by LiteRT-LM Omni, the SRT landed in the
 * Library; segment times are proportional estimates). */
const MEDIA_CAPTIONS_OK = {
  kind: "media_captions",
  engine: "litert-omni",
  text: "Halo, nama saya Damayanti. Saya sedang menguji pengenalan suara bahasa Indonesia di perangkat ini.",
  segments: [
    { start: 0, end: 4.1, text: "Halo, nama saya Damayanti." },
    { start: 4.1, end: 7.4, text: "Saya sedang menguji pengenalan suara bahasa Indonesia di perangkat ini." },
  ],
  durationSecs: 7.4,
  language: "id",
  srtFileId: "doc_srt",
  vttFileId: null,
  timingsEstimated: true,
  elapsedMs: 2345,
  note: "Transkrip 7.4 detik dalam 2 segmen — penanda waktu SRT/VTT diestimasi proporsional.",
};

describe("dispatch gate: media_caption claims its transcript", () => {
  it("renders the transcript card with its segments and run facts", () => {
    const node = renderStepReport("media_caption", JSON.stringify(MEDIA_CAPTIONS_OK));
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("Damayanti");
    expect(markup).toContain("menguji pengenalan suara");
    expect(markup).toContain("7.4s");
    expect(markup).toContain("2 segmen");
    expect(markup).toContain("taksiran waktu");
    expect(markup).toContain("0s–4.1s");
    expect(markup).toContain("Subtitel SRT di Library");
  });

  it("renders through the chat registry too", () => {
    expect(renderToolOutput("media_caption", MEDIA_CAPTIONS_OK)).not.toBeNull();
    expect(renderMediaCaptions(MEDIA_CAPTIONS_OK)).not.toBeNull();
  });

  it("refuses a foreign payload instead of half-rendering it", () => {
    expect(renderMediaCaptions({ kind: "media_edit", fileId: "doc_x" })).toBeNull();
    expect(renderMediaCaptions({ kind: "media_captions" })).toBeNull();
  });
});
/** `media_3d_model` envelope, verbatim from `src-tauri/src/logic/sculta_tools.rs`
 * (the solids lane: the kernel evaluates the script, exports the scene into the
 * office store, and reports each part's measured geometry). */
const MEDIA_3D_MODEL_OK = {
  kind: "media_3d_model",
  lane: "3d",
  engine: "Sculta",
  fileId: "doc_m3d1",
  fileName: "bracket.step",
  format: "step",
  unit: "mm",
  bytes: 24576,
  imported: null,
  ok: true,
  parts: [
    {
      name: "bracket",
      faces: 210,
      tris: 416,
      verts: 424,
      volume: 18345.6,
      surfaceArea: 9120.4,
      watertight: true,
      components: 1,
      nonManifoldEdges: 0,
      boundaryEdges: 0,
      degenerateFaces: 0,
      size: [40, 20, 4],
    },
  ],
  issues: [] as string[],
  lints: [] as string[],
  text: "",
  elapsedMs: 12.4,
  script: "bracket = box(40, 20, 4) - cyl(r=4, h=10)",
  note: "Model tersimpan di Library — sisipkan ke dokumen dengan kawai-file://doc_m3d1.",
};

const MEDIA_3D_MODEL_NEEDS_ATTENTION = {
  ...MEDIA_3D_MODEL_OK,
  fileId: "doc_m3d2",
  fileName: "tray.3mf",
  format: "3mf",
  imported: "hero.glb",
  ok: false,
  parts: [{ ...MEDIA_3D_MODEL_OK.parts[0], name: "imported", watertight: false, boundaryEdges: 12, components: 2 }],
  issues: ["imported: 12 boundary edges, 2 shells — the solid is not closed"],
  lints: ["WARN [wall-thin] imported: wall 0.40 mm below the 0.80 mm print minimum"],
  script: "imported | shell(0.0)",
  note: "File tetap tersimpan di Library, tapi geometrinya belum solid (1 masalah) — perbaiki `issues` pada script di bawah, lalu panggil ulang.",
};

describe("dispatch gate: media_3d_model claims its solid", () => {
  it("renders a card, never the fallback", () => {
    const node = renderStepReport("media_3d_model", JSON.stringify(MEDIA_3D_MODEL_OK));
    expect(node, "media_3d_model fell through to the generic fallback").not.toBeNull();
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("STEP");
    expect(markup).toContain("bracket.step");
    expect(markup).toContain("bracket");
    expect(markup).toContain("Solid");
    expect(markup).toContain("mm");
  });

  it("shows the repair signal when the geometry is not solid", () => {
    const node = renderStepReport("media_3d_model", JSON.stringify(MEDIA_3D_MODEL_NEEDS_ATTENTION));
    expect(node).not.toBeNull();
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("Needs attention");
    expect(markup).toContain("boundary edges");
    expect(markup).toContain("wall-thin");
  });

  it("renders through the chat registry too", () => {
    expect(renderToolOutput("media_3d_model", MEDIA_3D_MODEL_OK)).not.toBeNull();
    expect(renderMedia3dModel(MEDIA_3D_MODEL_OK)).not.toBeNull();
  });

  it("refuses a foreign payload instead of half-rendering it", () => {
    expect(renderMedia3dModel({ kind: "media_3d", fileId: "doc_x" })).toBeNull();
    expect(renderMedia3dModel({ kind: "media_3d_model" })).toBeNull();
  });
});

/** `media_level` envelope, verbatim from `src-tauri/src/logic/caulker_tools.rs`
 * (the level lane: Caulker evaluates the script, exports the level into the
 * office store, and the VERDICT — the leak, the navmesh, each declared
 * reach/sight assertion — is the product; `ok:false` still lands the file). */
const MEDIA_LEVEL_OK = {
  kind: "media_level",
  lane: "level",
  engine: "Caulker",
  fileId: "f97112702060544000-0000",
  fileName: "arena.map",
  format: "map",
  bytes: 11700,
  imported: null,
  ok: true,
  brushes: 17,
  invalidBrushes: [] as string[],
  volumeM3: 355.128,
  rooms: ["atrium", "hall"],
  leak: { leaked: false, leakedEntity: null, entityInSolid: null, escapePathPoints: 0, voxelSize: 0.18200000000000002 },
  nav: { islands: 1, walkableAreaM2: 204.25, minHeadroom: 3.0, nodes: 3268, voxelXy: 0.25 },
  fgdErrors: [] as string[],
  reach: [{ from: "p1", to: "flag", reachable: true, pathLenM: 9.250732975164938, reason: null }],
  sight: [],
  text: "OK [75.53ms] brushes=17 (+17) rooms=2 entities=2 (+2)\ninvariants: LEAKS=0 invalid=0 vol=355.1m3 nav=204.2m2 islands=1 headroom_min=3.00m size=[23.6,12.8,5.3]\nquery: reachable(p1->flag)=ok len=9.25m pts=37\n",
  issues: [] as string[],
  elapsedMs: 80.208,
  script:
    'nav(capsule_r=0.38, capsule_h=1.8, max_step=0.32, voxel=0.25)\natrium = room(14, 12, 4.5, wall=0.4)\nhall = attach(atrium, east, w=8, d=8, h=3.6, wall=0.4, door_w=2.4, door_h=3.0)\nplatform(3.0, 3.0, 0.28, at=(0.0, 0.0, 0.0), name="dais")\nspawn("p1", at=(-4.0, 0.0, 0.0))\ngoal("flag", at=(5.0, 0.0, 0.0))\nassert leaks == 0\nassert reachable("p1", "flag")',
  note: "Level tersimpan di Library — sisipkan dengan kawai-file://f97112702060544000-0000.",
};

const MEDIA_LEVEL_LEAKY = {
  ...MEDIA_LEVEL_OK,
  fileId: "f97112702076691000-0001",
  fileName: "leaky.map",
  bytes: 5935,
  ok: false,
  brushes: 9,
  volumeM3: 66.94400000000006,
  rooms: ["r"],
  leak: { leaked: true, leakedEntity: "r", entityInSolid: null, escapePathPoints: 16, voxelSize: 0.13 },
  nav: { islands: 1, walkableAreaM2: 85.5625, minHeadroom: 3.0, nodes: 1369, voxelXy: 0.25 },
  reach: [],
  text: "OK [13.38ms] brushes=9 (+9) rooms=1 entities=0 (+0)\ninvariants: LEAKS=LEAK invalid=0 vol=66.9m3 nav=85.6m2 islands=1 headroom_min=3.00m size=[10.4,10.4,3.4]\n",
  issues: [
    "the level LEAKS to the void at 'r' (16 escape path point(s)) — seal the shell: every room needs floor, ceiling and all four walls, and a doorway is a carve_door on a sealed wall",
  ],
  elapsedMs: 14.627416,
  script: "r = room(10, 10, 3, wall=0.2) | carve_shaft(top, w=2, d=2, at=(0, 0))",
  note: "File tetap tersimpan di Library, tapi level belum lolos verifikasi (1 masalah) — perbaiki `issues` pada script di bawah, lalu panggil ulang.",
};

/** `media_mesh` envelope, verbatim from `src-tauri/src/logic/hullyeah_tools.rs`
 * (the mesh lane: Hullyeah conditions the mesh, exports it, and the measured
 * HEALTH is the grade; `uv`/`hulls`/`physics` are absent when the script never
 * asked for them, and a failed strict `assert` rides `issues`). `stats` is the
 * engine's own JSON dump, carried whole. */
const MESH_STATS_OK = {
  area: 4.715176,
  asset: "chair",
  bbox: { max: [0.500955, 0.500914, 1.0], min: [-0.500955, -0.500914, 0.0], size: [1.00191, 1.001829, 1.0] },
  boundary_edges: 8,
  components: 1,
  elapsed_ms: 49.109,
  errors: [] as string[],
  genus: null,
  grounded: true,
  hulls: { concavity: 0.94398, count: 8, max_verts: 19, volume: 0.238285 },
  materials: [] as string[],
  non_manifold_edges: 0,
  ok: true,
  parts: [] as string[],
  physics: {
    com: [-0.004668, 3.612357, -2.249427],
    com_visual_offset: 4.513026,
    density: 650.0,
    inertia: [1e-12, 1e-12, 1e-12, -0.160261324, 0.0648497875, -125.254602],
    mass: 12.383897,
    principal_inertia: [1e-12, 125.254805, 1e-12],
    stable: false,
    support_margin: -3.114217,
    tip_angle_deg: -90.0,
  },
  small_loops: 1,
  small_loops_per_1k: 10.8696,
  tris: 92,
  uv: { charts: 12, coverage: 0.81249, overlap: 0, texel_cv: 0.00017 },
  valence_irregularity: 0.23529,
  verts: 51,
  volume: 0.013349,
  watertight: false,
  winding_conflicts: 0,
  zero_area_tris: 0,
  zero_face_pct: 0.0,
};

const MESH_STATS_FAIL = {
  area: 2.990231,
  asset: "chair",
  bbox: {
    max: [0.351994, 0.351702, 1.151831],
    min: [-0.351887, -0.350837, -0.001921],
    size: [0.70388, 0.702538, 1.153752],
  },
  boundary_edges: 0,
  components: 6,
  elapsed_ms: 4.372,
  errors: ["assert watertight failed: B=0 NM=2 WC=0 degen=0"],
  genus: null,
  grounded: true,
  materials: [] as string[],
  non_manifold_edges: 2,
  ok: false,
  parts: [] as string[],
  small_loops: 0,
  small_loops_per_1k: 0.0,
  tris: 288,
  valence_irregularity: 0.22876,
  verts: 153,
  volume: 0.102944,
  watertight: false,
  winding_conflicts: 0,
  zero_area_tris: 0,
  zero_face_pct: 0.0,
};

const MEDIA_MESH_OK = {
  kind: "media_mesh",
  lane: "mesh",
  engine: "Hullyeah",
  fileId: "f97112702128110000-0002",
  fileName: "chair.glb",
  format: "glb",
  bytes: 17892,
  imported: null,
  ok: true,
  health: {
    verts: 51,
    tris: 92,
    watertight: false,
    components: 1,
    boundaryEdges: 8,
    nonManifoldEdges: 0,
    zeroAreaTris: 0,
    size: [1.0019103404552272, 1.0018288659687524, 1.0],
  },
  uv: { charts: 12, coverage: 0.8124941640420029, overlappingCharts: 0, texelCv: 0.0001700541856420902 },
  hulls: { hulls: 8, maxVertsPerHull: 19, concavityRatio: 0.9439799371486626, totalHullVolume: 0.23828477729454847 },
  physics: {
    mass: 12.383896721253532,
    stable: false,
    supportMargin: -3.114217080015304,
    tipAngleDeg: -89.99998160186716,
    comVisualOffset: 4.5130259145700595,
  },
  lods: 0,
  stats: MESH_STATS_OK,
  text: "OK [49.11ms] asset=chair V=51 F=92 (+92) WT=open B=8 NM=0 WC=0 C=1\ntopo: val_irr=0.235 sl_1k=10.87 small_loops=1 zf=0.00%\nbounds: vol=0.0133m3 area=4.715m2 size=[1.00,1.00,1.00] grounded=true\nuv: charts=12 coverage=81.2% overlap=0 texel_cv=0.00\nhulls: count=8 max_verts=19 concavity=94.4% hull_vol=0.2383m3\nphysics: mass=12.384kg rho=650kg/m3 com=[-0.005,3.612,-2.249] I=[1.000e-12,1.253e2,1.000e-12] stable=false margin=-3.114m tip=-90.0deg\n",
  issues: [] as string[],
  elapsedMs: 50.666709,
  script:
    'scan_fixture("chair", subdiv=2, noise=0.002)\n| weld(eps=1e-4)\n| repair_non_manifold()\n| keep_largest(1)\n| fix_normals()\n| reorient(up="y")\n| normalize(height=1.0, center=true, ground=true)\n| decimate(tris=800)\n| uv_pack(angle=45, margin=0.01)\n| decompose(max_hulls=8, concavity=0.08, max_verts=32)\n| physics(density=650.0)',
  note: "Mesh tersimpan di Library — sisipkan dengan kawai-file://f97112702128110000-0002.",
};

/** The same lane when the script asked for nothing but geometry: every
 * optional block is absent, which is the null-guard fixture. */
const MEDIA_MESH_OPEN = {
  kind: "media_mesh",
  lane: "mesh",
  engine: "Hullyeah",
  fileId: "f97112702158769000-0003",
  fileName: "open-mesh.glb",
  format: "glb",
  bytes: 1300,
  imported: "triangle.obj",
  ok: true,
  health: {
    verts: 3,
    tris: 1,
    watertight: false,
    components: 1,
    boundaryEdges: 3,
    nonManifoldEdges: 0,
    zeroAreaTris: 0,
    size: [1, 1, 0],
  },
  uv: null,
  hulls: null,
  physics: null,
  lods: 0,
  stats: {},
  text: "",
  issues: [] as string[],
  elapsedMs: 0.6525,
  script: "",
  note: "Mesh tersimpan di Library — sisipkan dengan kawai-file://f97112702158769000-0003.",
};

const MEDIA_MESH_STRICT_FAIL = {
  kind: "media_mesh",
  lane: "mesh",
  engine: "Hullyeah",
  fileId: "f97112807760958000-0005",
  fileName: "chair-strict.glb",
  format: "glb",
  bytes: 9556,
  imported: null,
  ok: false,
  health: {
    verts: 153,
    tris: 288,
    watertight: false,
    components: 6,
    boundaryEdges: 0,
    nonManifoldEdges: 2,
    zeroAreaTris: 0,
    size: [0.7038804414886505, 0.7025383540495609, 1.1537516078949304],
  },
  uv: null,
  hulls: null,
  physics: null,
  lods: 0,
  stats: MESH_STATS_FAIL,
  text: "ROLLBACK [4.37ms] asset=chair V=153 F=288 (+288) WT=open B=0 NM=2 WC=0 C=6\ntopo: val_irr=0.229 sl_1k=0.00 small_loops=0 zf=0.00%\nbounds: vol=0.1029m3 area=2.990m2 size=[0.70,0.70,1.15] grounded=true\nerror: assert watertight failed: B=0 NM=2 WC=0 degen=0\n",
  issues: [
    "assert watertight failed: B=0 NM=2 WC=0 degen=0",
    "a strict contract failed (see the engine summary) — relax the assertion or fix the mesh",
  ],
  elapsedMs: 5.069542,
  script: 'scan_fixture("chair", subdiv=2, noise=0.002)\n| weld(eps=1e-4)\n| decimate(tris=400)\n| assert watertight',
  note: "File tetap tersimpan di Library, tapi ada 2 masalah — baca `issues`, perbaiki `script` di bawah, lalu panggil ulang.",
};

describe("dispatch gate: media_level_design claims its level", () => {
  it("renders a card, never the fallback", () => {
    const node = renderStepReport("media_level_design", JSON.stringify(MEDIA_LEVEL_OK));
    expect(node, "media_level_design fell through to the generic fallback").not.toBeNull();
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("MAP");
    expect(markup).toContain("arena.map");
    expect(markup).toContain("Sealed");
    expect(markup).toContain("atrium");
    expect(markup).toContain("Reachable");
    expect(markup).toContain("Script (Caulker-Pipe)");
  });

  it("leads with the leak when the shell does not hold", () => {
    const node = renderStepReport("media_level_design", JSON.stringify(MEDIA_LEVEL_LEAKY));
    expect(node).not.toBeNull();
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("Leaks to the void at r");
    expect(markup).toContain("escape path points");
    expect(markup).toContain("Leaks");
    // The navmesh numbers are untrustworthy on a leaking level — the leak
    // must still print its own block, never replace the walkable figure.
    expect(markup).toContain("m² walkable");
  });

  it("renders through the chat registry too", () => {
    expect(renderToolOutput("media_level_design", MEDIA_LEVEL_OK)).not.toBeNull();
    expect(renderMediaLevel(MEDIA_LEVEL_OK)).not.toBeNull();
  });

  it("refuses a foreign payload instead of half-rendering it", () => {
    expect(renderMediaLevel({ kind: "media_mesh", fileId: "doc_x" })).toBeNull();
    expect(renderMediaLevel({ kind: "media_level" })).toBeNull();
    expect(renderMediaLevel({ ...MEDIA_LEVEL_OK, rooms: [] })).not.toBeNull();
  });
});

describe("dispatch gate: media_mesh_optimize claims its mesh", () => {
  it("renders a card, never the fallback", () => {
    const node = renderStepReport("media_mesh_optimize", JSON.stringify(MEDIA_MESH_OK));
    expect(node, "media_mesh_optimize fell through to the generic fallback").not.toBeNull();
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("GLB");
    expect(markup).toContain("chair.glb");
    expect(markup).toContain("81.2%");
    expect(markup).toContain("8 hulls");
    expect(markup).toContain("unstable");
    expect(markup).toContain("Script (Hullyeah-Pipe)");
  });

  it("survives a mesh with no UV, hulls or physics", () => {
    const node = renderStepReport("media_mesh_optimize", JSON.stringify(MEDIA_MESH_OPEN));
    expect(node).not.toBeNull();
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("triangle.obj");
    expect(markup).not.toContain("Collision hulls");
    expect(markup).not.toContain("UV layout");
  });

  it("shows the repair signal when a strict contract failed", () => {
    const node = renderStepReport("media_mesh_optimize", JSON.stringify(MEDIA_MESH_STRICT_FAIL));
    expect(node).not.toBeNull();
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("Needs attention");
    expect(markup).toContain("2 non-manifold edges");
    expect(markup).toContain("assert watertight failed");
  });

  it("renders through the chat registry too", () => {
    expect(renderToolOutput("media_mesh_optimize", MEDIA_MESH_OK)).not.toBeNull();
    expect(renderMediaMesh(MEDIA_MESH_OK)).not.toBeNull();
  });

  it("refuses a foreign payload instead of half-rendering it", () => {
    expect(renderMediaMesh({ kind: "media_level", fileId: "doc_x" })).toBeNull();
    expect(renderMediaMesh({ kind: "media_mesh" })).toBeNull();
    expect(renderMediaMesh({ ...MEDIA_MESH_OK, uv: null })).not.toBeNull();
  });
});

/** media_vector_draw envelope, verbatim from the Clipen lane
 *  (`src-tauri/src/logic/clipen_tools.rs`). */
const MEDIA_VECTOR_SVG = {
  kind: "media_vector",
  lane: "2d",
  engine: "Clipen",
  fileId: "f97113190417257000-0000",
  fileName: "plate.svg",
  format: "svg",
  bytes: 574,
  imported: null,
  ok: true,
  artboard: { height: 600.0, units: "px", width: 800.0 },
  elapsedMs: 2.8040000000000003,
  issues: [],
  note: "Gambar tersimpan di Library — sisipkan ke dokumen dengan kawai-file://f97113190417257000-0000.",
  raster: null,
  script: "r = rect(120, 80)\nc = circle(40) | move(60, 40)\nshape = r | union(c)",
  shapes: 3,
  text: "",
};

/** The same lane exported to raster: the artboard is still 800 × 600 px, but
 *  the `png` the engine wrote is 1365 × 1024 — derived from the artboard
 *  aspect, not from the rect that was drawn. */
const MEDIA_VECTOR_RASTER = {
  kind: "media_vector",
  lane: "2d",
  engine: "Clipen",
  fileId: "f97113190760726000-0001",
  fileName: "plate-raster.png",
  format: "png",
  bytes: 5592557,
  imported: null,
  ok: true,
  artboard: { height: 600.0, units: "px", width: 800.0 },
  elapsedMs: 343.230584,
  issues: [],
  note: "Gambar tersimpan di Library — sisipkan ke dokumen dengan kawai-file://f97113190760726000-0001.",
  raster: "1365x1024",
  script: "r = rect(240, 160)",
  shapes: 1,
  text: "",
};

/** The one Clipen outcome that stores a file and still fails: an open path has
 *  no closed contour for the Forma bridge to extrude. */
const MEDIA_VECTOR_FORMA_FAIL = {
  kind: "media_vector",
  lane: "2d",
  engine: "Clipen",
  fileId: "f97113363073875000-0001",
  fileName: "open-profile.forma",
  format: "forma",
  bytes: 91,
  imported: null,
  ok: false,
  artboard: { height: 600.0, units: "px", width: 800.0 },
  elapsedMs: 0.276208,
  issues: [
    "no closed contour to extrude — the Forma bridge only exports closed shapes; close the path (`close()`, or end it where it started) and export again",
  ],
  note: "File tetap tersimpan di Library, tapi ada 1 masalah — baca `issues`, perbaiki `script` di bawah, lalu panggil ulang.",
  raster: null,
  script: "p = polyline([(0, 0), (40, 0), (40, 20)])",
  shapes: 1,
  text: "",
};

describe("dispatch gate: media_vector_draw claims its drawing", () => {
  it("renders a card, never the fallback", () => {
    const node = renderStepReport("media_vector_draw", JSON.stringify(MEDIA_VECTOR_SVG));
    expect(node, "media_vector_draw fell through to the generic fallback").not.toBeNull();
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("SVG");
    expect(markup).toContain("plate.svg");
    expect(markup).toContain("800 × 600 px");
    expect(markup).toContain("Exported");
    expect(markup).toContain("Script (Clipen-Pipe)");
  });

  it("reports the raster a png export actually produced", () => {
    const node = renderStepReport("media_vector_draw", JSON.stringify(MEDIA_VECTOR_RASTER));
    expect(node).not.toBeNull();
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("PNG");
    expect(markup).toContain("1365 × 1024 px");
  });

  it("shows the repair signal when the forma bridge refused the drawing", () => {
    const node = renderStepReport("media_vector_draw", JSON.stringify(MEDIA_VECTOR_FORMA_FAIL));
    expect(node).not.toBeNull();
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("Needs attention");
    expect(markup).toContain("no closed contour to extrude");
    expect(markup).toContain("Extrusion profile");
  });

  it("renders through the chat registry too", () => {
    expect(renderToolOutput("media_vector_draw", MEDIA_VECTOR_SVG)).not.toBeNull();
    expect(renderMediaVector(MEDIA_VECTOR_SVG)).not.toBeNull();
  });

  it("refuses a foreign payload instead of half-rendering it", () => {
    expect(renderMediaVector({ kind: "media_rig", fileId: "doc_x" })).toBeNull();
    expect(renderMediaVector({ kind: "media_vector" })).toBeNull();
    expect(renderMediaVector({ ...MEDIA_VECTOR_SVG, raster: "junk" })).not.toBeNull();
  });
});

/** media_world_generate envelope, verbatim from the Rootcause lane
 *  (`src-tauri/src/logic/rootcause_tools.rs`). One call exports ONE asset of a
 *  coupled scene, so `assets` is what the run touched and `asset` is the one
 *  that landed. */
const MEDIA_WORLD_TREE = {
  kind: "media_world",
  lane: "world",
  engine: "Rootcause",
  fileId: "f97113191401966000-0002",
  fileName: "valley.glb",
  format: "glb",
  bytes: 2016700,
  ok: true,
  asset: "pine",
  assets: [
    {
      geometry_hash: "3cd87806335b2bd2",
      name: "alpine",
      seed: 42,
      skin_joints: 0,
      species: "terrain_alpine",
      terrain_max_slope_deg: 68.71453857421875,
      terrain_mean_svf: 0.7143691182136536,
      terrain_relief_m: 171.8331756591797,
      triangles: 7938,
      vertices: 4096,
      wood_nm: 0,
    },
    {
      geometry_hash: "bfb5bbabe0d78af9",
      name: "water",
      seed: 42,
      skin_joints: 0,
      species: "hydro_water_network",
      triangles: 4542,
      vertices: 2780,
      water_coverage_pct: 45.41015625,
      wood_nm: 0,
    },
    {
      geometry_hash: "675576d9683f353c",
      moss_coverage_pct: 0.0,
      name: "cliffs",
      rock_boundary_edges: 0,
      rock_t_terminations: 149,
      seed: 42,
      skin_joints: 0,
      species: "cliffs_limestone",
      triangles: 31892,
      vertices: 15991,
      wood_nm: 0,
    },
    {
      eco_instances: 282,
      geometry_hash: "77f5b4f931b55d9c",
      name: "forest",
      seed: 42,
      skin_joints: 0,
      species: "eco_temperate",
      triangles: 10194,
      vertices: 5788,
      wood_nm: 0,
    },
    {
      geometry_hash: "d40fa1896684bb20",
      hsu_settled_error_m: 1.980453362193657e-6,
      min_buckling_safety: 4.349999904632568,
      name: "pine",
      seed: 42,
      skin_joints: 128,
      species: "scots_pine",
      triangles: 15728,
      vertices: 16363,
      wind_max_sway_m: 0.1554141640663147,
      wood_nm: 0,
    },
  ],
  elapsedMs: 639.7599590000001,
  issues: [],
  lint: [],
  note: "Aset dunia tersimpan di Library — sisipkan dengan kawai-file://f97113191401966000-0002.",
  script:
    'units("m")\nseed(42)\ntarget("threejs")\nalpine = uplift_ridge(size=64, cell_m=5.0, peak_m=150.0, azimuth=28.0)\n  | erode_analytical(time_myr=0.85, stages=16)\n  | soil_creep(years=280.0)\n  | detail_zero_drift(amp_m=1.2)\nwater = water_network(terrain="alpine", river_thresh=0.032, lake_height_m=7.5)\ncliffs = extract_cliffs(terrain="alpine", lithology="limestone", min_slope=35.0, moss=0.45)\nforest = ecosystem(terrain="alpine", biome="temperate", years=65, cliffs="cliffs")\npine = tree(species="scots_pine", age=0.85, height=13.5)\n  | auto_rig(beam="habel", preload="sag_free", buckling_margin=4.0)\n  | wind(mode="pivot_painter_2", gust_mps=12.0)',
  seed: 42,
  skinJoints: 128,
  species: "scots_pine",
  stats: {
    aabb_max: [8.3720121383667, 6.474249839782715, 15.065367698669434],
    aabb_min: [-7.093853950500488, -6.642984390258789, -0.03606802970170975],
    floating_leaves: {
      floating_vertices: 0,
      max_distance_to_skeleton_m: 1.5906846523284912,
      total_foliage_vertices: 12960,
    },
    lod_ratios: [1.0],
    silhouette_iou: null,
    summary: {
      geometry_hash: "d40fa1896684bb20",
      hsu_settled_error_m: 1.980453362193657e-6,
      min_buckling_safety: 4.349999904632568,
      name: "pine",
      seed: 42,
      skin_joints: 128,
      species: "scots_pine",
      triangles: 15728,
      vertices: 16363,
      wind_max_sway_m: 0.1554141640663147,
      wood_nm: 0,
    },
    wood_manifold: {
      boundary_edges: 0,
      degenerate_triangles: 0,
      non_manifold_edges: 0,
      triangles: 5360,
      unique_edges: 8040,
      winding_conflicts: 0,
    },
  },
  target: "three_js",
  terrain: null,
  totalAssets: 5,
  triangles: 15728,
  vertices: 16363,
};

/** The terrain summary is the only camelCase block in this envelope; it is
 *  present exactly when the run produced terrain as an asset. */
const MEDIA_WORLD_TERRAIN = {
  kind: "media_world",
  lane: "world",
  engine: "Rootcause",
  fileId: "f97113191843980000-0003",
  fileName: "ridge-diag.png",
  format: "terrain_diag_png",
  bytes: 1801472,
  ok: true,
  asset: "t",
  assets: [
    {
      geometry_hash: "29777ad7e3d826ff",
      name: "t",
      seed: 42,
      skin_joints: 0,
      species: "terrain_alpine",
      terrain_max_slope_deg: 74.69203186035156,
      terrain_mean_svf: 0.7145451903343201,
      terrain_relief_m: 155.3282470703125,
      triangles: 7938,
      vertices: 4096,
      wood_nm: 0,
    },
  ],
  elapsedMs: 440.444709,
  issues: [],
  lint: [],
  note: "Aset dunia tersimpan di Library — sisipkan dengan kawai-file://f97113191843980000-0003.",
  script: "t = uplift_ridge(size=64, cell_m=5.0, peak_m=120.0) | erode_analytical(time_myr=0.8)",
  seed: 42,
  skinJoints: 0,
  species: "terrain_alpine",
  stats: {
    aabb_max: [157.5, 157.5, 155.3282470703125],
    aabb_min: [-157.5, -157.5, 0.0],
    floating_leaves: null,
    lod_ratios: [1.0],
    silhouette_iou: null,
    summary: {
      geometry_hash: "29777ad7e3d826ff",
      name: "t",
      seed: 42,
      skin_joints: 0,
      species: "terrain_alpine",
      terrain_max_slope_deg: 74.69203186035156,
      terrain_mean_svf: 0.7145451903343201,
      terrain_relief_m: 155.3282470703125,
      triangles: 7938,
      vertices: 4096,
      wood_nm: 0,
    },
    wood_manifold: {
      boundary_edges: 0,
      degenerate_triangles: 0,
      non_manifold_edges: 0,
      triangles: 0,
      unique_edges: 0,
      winding_conflicts: 0,
    },
  },
  target: "three_js",
  terrain: { maxSlopeDeg: 74.69203186035156, meanSvf: 0.7145451903343201, reliefM: 155.3282470703125 },
  totalAssets: 1,
  triangles: 7938,
  vertices: 4096,
};

/** A single-asset scene with no terrain block at all. */
const MEDIA_WORLD_GALE = {
  kind: "media_world",
  lane: "world",
  engine: "Rootcause",
  fileId: "f97113363293985000-0002",
  fileName: "gale.glb",
  format: "glb",
  bytes: 2017872,
  ok: true,
  asset: "pine",
  assets: [
    {
      geometry_hash: "e3a0f2ac355847b8",
      hsu_settled_error_m: 4.805480102731963e-7,
      min_buckling_safety: 4.34999942779541,
      name: "pine",
      seed: 7,
      skin_joints: 128,
      species: "scots_pine",
      triangles: 15728,
      vertices: 16363,
      wind_max_sway_m: 0.4158630669116974,
      wood_nm: 0,
    },
  ],
  elapsedMs: 220.881709,
  issues: [],
  lint: [],
  note: "Aset dunia tersimpan di Library — sisipkan dengan kawai-file://f97113363293985000-0002.",
  script:
    'units("m")\nseed(7)\ntarget("threejs")\npine = tree(species="scots_pine", age=0.85, height=60.0)\n  | wind(mode="pivot_painter_2", gust_mps=90.0)',
  seed: 7,
  skinJoints: 128,
  species: "scots_pine",
  stats: {
    aabb_max: [19.683807373046875, 21.02840805053711, 63.56557083129883],
    aabb_min: [-22.51536750793457, -24.11247444152832, -0.3279631733894348],
    floating_leaves: {
      floating_vertices: 0,
      max_distance_to_skeleton_m: 1.579115390777588,
      total_foliage_vertices: 12960,
    },
    lod_ratios: [1.0],
    silhouette_iou: null,
    summary: {
      geometry_hash: "e3a0f2ac355847b8",
      hsu_settled_error_m: 4.805480102731963e-7,
      min_buckling_safety: 4.34999942779541,
      name: "pine",
      seed: 7,
      skin_joints: 128,
      species: "scots_pine",
      triangles: 15728,
      vertices: 16363,
      wind_max_sway_m: 0.4158630669116974,
      wood_nm: 0,
    },
    wood_manifold: {
      boundary_edges: 0,
      degenerate_triangles: 0,
      non_manifold_edges: 0,
      triangles: 5360,
      unique_edges: 8040,
      winding_conflicts: 0,
    },
  },
  target: "three_js",
  terrain: null,
  totalAssets: 1,
  triangles: 15728,
  vertices: 16363,
};

describe("dispatch gate: media_world_generate claims its world", () => {
  it("renders a card, never the fallback", () => {
    const node = renderStepReport("media_world_generate", JSON.stringify(MEDIA_WORLD_TREE));
    expect(node, "media_world_generate fell through to the generic fallback").not.toBeNull();
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("GLB");
    expect(markup).toContain("valley.glb");
    expect(markup).toContain("5 in the scene");
    expect(markup).toContain("scots_pine");
    expect(markup).toContain("Script (Rootcause-Pipe)");
    expect(markup).toContain("Engine stats");
  });

  it("leads with the terrain when the run produced one", () => {
    const node = renderStepReport("media_world_generate", JSON.stringify(MEDIA_WORLD_TERRAIN));
    expect(node).not.toBeNull();
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("TERRAIN_DIAG_PNG");
    expect(markup).toContain("ridge-diag.png");
    expect(markup).toContain("Terrain");
    expect(markup).toContain("155.328247 m relief");
  });

  it("renders a single-asset scene with no terrain block", () => {
    const node = renderStepReport("media_world_generate", JSON.stringify(MEDIA_WORLD_GALE));
    expect(node).not.toBeNull();
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("gale.glb");
    expect(markup).toContain("1 in the scene");
    expect(markup).toContain("0.415863 m sway");
    expect(markup).not.toContain("Terrain");
  });

  it("renders through the chat registry too", () => {
    expect(renderToolOutput("media_world_generate", MEDIA_WORLD_TREE)).not.toBeNull();
    expect(renderMediaWorld(MEDIA_WORLD_TREE)).not.toBeNull();
  });

  it("refuses a foreign payload instead of half-rendering it", () => {
    expect(renderMediaWorld({ kind: "media_vector", fileId: "doc_x" })).toBeNull();
    expect(renderMediaWorld({ kind: "media_world" })).toBeNull();
    expect(renderMediaWorld({ ...MEDIA_WORLD_TREE, stats: {} })).not.toBeNull();
  });
});

/** media_rig_animate envelope, verbatim from the BoneDry lane
 *  (`src-tauri/src/logic/bonedry_tools.rs`). `totalMassKg` is the engine's own
 *  naive volume × density estimate, not a weighing. */
const MEDIA_RIG_GEARBOX = {
  kind: "media_rig",
  lane: "rig",
  engine: "BoneDry",
  fileId: "f97113191866594000-0004",
  fileName: "gearbox.glb",
  format: "glb",
  bytes: 24272,
  imported: null,
  ok: true,
  clipFrames: 61,
  clipName: "spin",
  domain: "3d",
  elapsedMs: 21.726,
  extraFiles: [],
  issues: [],
  joints: 2,
  links: 3,
  lint: [],
  loops: 0,
  maxLoopResidualM: 0.0,
  note: "Rig/animasi tersimpan di Library — sisipkan dengan kawai-file://f97113191866594000-0004.",
  script:
    'units("m")\nrig = part_gear("drive_gear", teeth=24, module=4.0, thickness=12.0, at=(0,0,0.048))\n  | part_gear("pinion_gear", teeth=12, module=4.0, thickness=12.0, at=(0.09,0,0.048))\n  | part_box("base", size=(0.2,0.12,0.02), at=(0.045,0,0.01))\n  | rig_from_parts(root="base", name="gearbox", density=7850)\n  | joint("j_drive", parent="base", child="drive_gear", type="hinge", anchor=(0,0,0.048), axis=(0,0,1))\n  | joint("j_pinion", parent="base", child="pinion_gear", type="hinge", anchor=(0.09,0,0.048), axis=(0,0,1))\n  | gear_couple("mesh", master="j_drive", slave="j_pinion", ratio=-2.0)\nclip = rig | animate(name="spin", duration=2.0, fps=30, loop=true)\n  | actuate("j_drive", from=0, to=360, continuous=true)\n  | lint(swept_collision=true)',
  skinRefine: [],
  totalMassKg: 803084829.0682298,
};

/** The same rig with no clip: every clip field is null, never absent. */
const MEDIA_RIG_STATIC = {
  kind: "media_rig",
  lane: "rig",
  engine: "BoneDry",
  fileId: "f97113191869052000-0005",
  fileName: "gearbox-static.glb",
  format: "glb",
  bytes: 17380,
  imported: null,
  ok: true,
  clipFrames: null,
  clipName: null,
  domain: "3d",
  elapsedMs: 1.822,
  extraFiles: [],
  issues: [],
  joints: 1,
  links: 3,
  lint: [],
  loops: 0,
  maxLoopResidualM: null,
  note: "Rig/animasi tersimpan di Library — sisipkan dengan kawai-file://f97113191869052000-0005.",
  script:
    'units("m")\nrig = part_gear("drive_gear", teeth=24, module=4.0, thickness=12.0, at=(0,0,0.048))\n  | part_gear("pinion_gear", teeth=12, module=4.0, thickness=12.0, at=(0.09,0,0.048))\n  | part_box("base", size=(0.2,0.12,0.02), at=(0.045,0,0.01))\n  | rig_from_parts(root="base", name="gearbox", density=7850)\n  | joint("j_drive", parent="base", child="drive_gear", type="hinge", anchor=(0,0,0.048), axis=(0,0,1))',
  skinRefine: [],
  totalMassKg: 803084829.0682298,
};

/** The 2D lane: a spritesheet plus its atlas, and the warning lint findings a
 *  walk cycle earns when the feet slide — `ok` stays true. */
const MEDIA_RIG_2D = {
  kind: "media_rig",
  lane: "rig",
  engine: "BoneDry",
  fileId: "f97113364037144000-0005",
  fileName: "hero-walk.png",
  format: "spritesheet_png",
  bytes: 29703,
  imported: null,
  ok: true,
  clipFrames: 25,
  clipName: "walk",
  domain: "2d",
  elapsedMs: 182.382667,
  extraFiles: [{ fileId: "f97113364037501000-0006", fileName: "hero-walk-bonedry-out.atlas.json" }],
  issues: [],
  joints: 12,
  links: 13,
  lint: [
    {
      code: "FOOT_SLIDE_2D",
      links: ["foot_L"],
      message: "Foot 'foot_L' slides at 1.182 m/s during ground stance (limit 0.200 m/s)",
      severity: "warning",
      time_range: [0.0, 1.0],
    },
    {
      code: "FOOT_SLIDE_2D",
      links: ["foot_R"],
      message: "Foot 'foot_R' slides at 1.182 m/s during ground stance (limit 0.200 m/s)",
      severity: "warning",
      time_range: [0.0, 1.0],
    },
  ],
  loops: 0,
  maxLoopResidualM: 0.0,
  note: "Rig/animasi tersimpan di Library — sisipkan dengan kawai-file://f97113364037144000-0005.",
  script:
    'units("px", ppu=100)\nrig = biped_2d("hero")\nclip = rig | animate(name="walk", duration=1.0, fps=24, loop=true)\n  | walk_cycle(stride=0.9, speed=1.2)\n  | lint(swept_collision=true, foot_slide=true, skin_collapse=true)',
  skinRefine: [],
  totalMassKg: 50.34012864070162,
};

describe("dispatch gate: media_rig_animate claims its rig", () => {
  it("renders a card, never the fallback", () => {
    const node = renderStepReport("media_rig_animate", JSON.stringify(MEDIA_RIG_GEARBOX));
    expect(node, "media_rig_animate fell through to the generic fallback").not.toBeNull();
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("GLB");
    expect(markup).toContain("gearbox.glb");
    expect(markup).toContain("spin");
    expect(markup).toContain("61 frames");
    expect(markup).toContain("3 links");
    expect(markup).toContain("Script (BoneDry-Pipe)");
  });

  it("says Static when the rig carries no clip", () => {
    const node = renderStepReport("media_rig_animate", JSON.stringify(MEDIA_RIG_STATIC));
    expect(node).not.toBeNull();
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("Static");
    expect(markup).not.toContain("frames");
  });

  it("shows the lint findings and the artifacts stored beside the sheet", () => {
    const node = renderStepReport("media_rig_animate", JSON.stringify(MEDIA_RIG_2D));
    expect(node).not.toBeNull();
    const markup = renderToStaticMarkup(node as never);
    expect(markup).toContain("SPRITESHEET_PNG");
    expect(markup).toContain("hero-walk.png");
    expect(markup).toContain("FOOT_SLIDE_2D");
    expect(markup).toContain("warning");
    expect(markup).toContain("0–1 s");
    expect(markup).toContain("Also stored");
    expect(markup).toContain("hero-walk-bonedry-out.atlas.json");
  });

  it("renders through the chat registry too", () => {
    expect(renderToolOutput("media_rig_animate", MEDIA_RIG_GEARBOX)).not.toBeNull();
    expect(renderMediaRig(MEDIA_RIG_GEARBOX)).not.toBeNull();
  });

  it("refuses a foreign payload instead of half-rendering it", () => {
    expect(renderMediaRig({ kind: "media_world", fileId: "doc_x" })).toBeNull();
    expect(renderMediaRig({ kind: "media_rig" })).toBeNull();
    expect(renderMediaRig({ ...MEDIA_RIG_GEARBOX, lint: null })).not.toBeNull();
  });
});

/** speech_synthesize envelope, verbatim from `src-tauri/src/logic/tts_tools.rs`. */
const SPEECH_AUDIO = {
  kind: "speech_audio",
  fileId: "doc_s1",
  fileName: "speech-halo-dunia.wav",
  voice: "F2",
  language: "ind",
  sampleRate: 24000,
  durationSeconds: 12.3,
  characters: 210,
  note: "Saved to the Library.",
};

const SPEECH_AUDIO_TRUNCATED = {
  ...SPEECH_AUDIO,
  fileId: "doc_s2",
  fileName: "speech-long.wav",
  truncated: true,
  note: "Saved to the Library. The text was longer than the speech limit, so only the beginning was read.",
};

describe("dispatch gate: speech synthesis claims its output", () => {
  it.each([
    ["speech_synthesize", SPEECH_AUDIO],
    ["speech_synthesize", SPEECH_AUDIO_TRUNCATED],
  ])("%s renders a card, never the fallback", (tool, payload) => {
    const node = renderStepReport(tool, JSON.stringify(payload));
    expect(node, `${tool} fell through to the generic fallback`).not.toBeNull();
  });

  it("names the voice and the stored clip", () => {
    const html = renderToStaticMarkup(
      renderStepReport("speech_synthesize", JSON.stringify(SPEECH_AUDIO)) as React.ReactElement,
    );
    expect(html).toContain("speech-halo-dunia.wav");
    expect(html).toContain("F2");
    expect(html).toContain("ind");
  });

  it("surfaces the truncation note instead of pretending the whole text was read", () => {
    const html = renderToStaticMarkup(
      renderStepReport("speech_synthesize", JSON.stringify(SPEECH_AUDIO_TRUNCATED)) as React.ReactElement,
    );
    expect(html).toContain("only the beginning was read");
  });

  it("renders through the chat registry too", () => {
    expect(renderSpeechAudio(SPEECH_AUDIO)).not.toBeNull();
    expect(renderToolOutput("speech_synthesize", SPEECH_AUDIO)).not.toBeNull();
  });

  it("refuses a foreign payload", () => {
    expect(renderSpeechAudio({ kind: "media_animation", fileId: "x" })).toBeNull();
    expect(renderSpeechAudio({ kind: "speech_audio" })).toBeNull();
  });
});

/** code-tools envelopes, verbatim field names from
 * `crates/toolsets/code-tools/{read,outline,grep,ast_grep,glob,edit,write}.rs` — the vibe-coding
 * wedge (`builtin.coder`). `op` is the Rust Debug of the engine's `FileOp`
 * ("Create" / "Update" / "Delete" / "Noop"), and the edit `diff` is the
 * engine's unified-diff text. */
const CODE_READ_FILE = {
  kind: "code_read",
  path: "src/lib.rs",
  dir: false,
  binary: false,
  bytes: 96,
  totalLines: 7,
  offset: 1,
  lines: [
    { n: 1, text: "pub fn greet() -> &'static str {" },
    { n: 2, text: '    "hello kawai"' },
    { n: 3, text: "}" },
  ],
  truncated: false,
};

/** `summary: true` reads: bodies are elided, `elided[]` names each gap. */
const CODE_READ_SUMMARY = {
  kind: "code_read",
  path: "src/long.rs",
  dir: false,
  binary: false,
  bytes: 512,
  totalLines: 25,
  offset: 1,
  lines: [
    { n: 1, text: "pub fn long_body() -> i32 {" },
    { n: 23, text: "}" },
    { n: 24, text: "" },
    { n: 25, text: "pub fn short() -> i32 { 1 }" },
  ],
  elided: [{ startLine: 2, endLine: 22, lines: 21 }],
  summary: { applied: true, language: "rust", parsed: true, targetLines: 6 },
  truncated: false,
  tag: "ED24",
};

const CODE_READ_DIR = {
  kind: "code_read",
  path: "src",
  dir: true,
  entries: [{ name: "lib.rs", type: "file", size: 96 }],
  truncated: false,
};

const CODE_GREP = {
  kind: "code_grep",
  pattern: "farewell",
  matches: [
    {
      file: "src/lib.rs",
      line: 5,
      text: "pub fn farewell() -> &'static str {",
      before: [{ line: 3, text: "}" }],
      after: [{ line: 6, text: '    "bye"' }],
    },
  ],
  totalMatches: 1,
  filesWithMatches: 1,
  filesSearched: 12,
  truncated: false,
};

const CODE_AST_GREP = {
  kind: "code_ast_grep",
  pattern: "$RECV.$METHOD($$$ARGS)",
  path: "src",
  language: null,
  matches: [
    {
      file: "src/calls.rs",
      line: 3,
      column: 5,
      endLine: 3,
      text: "value.max(3)",
      textTruncated: false,
      before: [{ line: 2, text: "    let value = compute(1, 2);" }],
      after: [{ line: 4, text: '    let parsed = serde_json::from_str(text).expect("json");' }],
      captures: { single: { RECV: "value", METHOD: "max" }, multi: { ARGS: ["3"] } },
    },
  ],
  filesWithMatches: 1,
  filesSearched: 12,
  truncated: false,
  warnings: [],
  missingGrammars: [],
};

const CODE_OUTLINE = {
  kind: "code_outline",
  path: "src/shapes.rs",
  language: "rust",
  totalLines: 8,
  items: [
    {
      name: "Point",
      symbolType: "struct",
      signature: "pub struct Point",
      startLine: 3,
      endLine: 3,
      exported: true,
      members: [
        { name: "x", symbolType: "field", signature: "pub x: i32", startLine: 3, endLine: 3, public: true },
        { name: "y", symbolType: "field", signature: "y: i32", startLine: 3, endLine: 3, public: false },
      ],
      membersOmitted: 0,
    },
    {
      name: "Point",
      symbolType: "class",
      signature: "impl Point",
      startLine: 5,
      endLine: 8,
      exported: false,
      members: [
        {
          name: "new",
          symbolType: "constructor",
          signature: "pub fn new() -> Self",
          startLine: 6,
          endLine: 6,
          public: true,
        },
      ],
      membersOmitted: 0,
    },
  ],
  importsOmitted: 1,
  truncated: false,
  note: null,
};

const CODE_GLOB = {
  kind: "code_glob",
  pattern: "**/*.rs",
  files: [{ path: "src/lib.rs", size: 96 }],
  truncated: false,
};

const CODE_EDIT = {
  kind: "code_edit",
  text: "Updated 1 row in src/lib.rs.",
  files: [
    {
      path: "src/lib.rs",
      op: "Update",
      diff: [
        "--- src/lib.rs",
        "+++ src/lib.rs",
        "@@ -4,4 +4,4 @@",
        " ",
        "pub fn farewell() -> &'static str {",
        '-    "bye"',
        '+    "see you"',
        "}",
      ].join("\n"),
      firstChangedLine: 6,
      warnings: [],
      parseRegressed: false,
    },
  ],
};

const CODE_WRITE = {
  kind: "code_write",
  stats: { bytes: 8, created: true },
  previousBytes: 0,
};

const CODE_AST_EDIT = {
  kind: "code_ast_edit",
  ops: [{ pat: "greet()", out: "salute()" }],
  paths: ["src"],
  filesSearched: 3,
  filesChanged: 2,
  totalEdits: 2,
  limitReached: false,
  truncated: false,
  warnings: [],
  missingGrammars: [],
  files: [
    {
      path: "src/main.rs",
      op: "rewrite",
      language: "Rust",
      edits: 1,
      diff: "@@ -1,3 +1,3 @@\n 1|fn main() {\n-2|    let a = greet();\n+2|    let a = salute();\n 3|}",
      firstChangedLine: 2,
      diffTruncated: false,
      diffOmitted: false,
      warnings: [],
    },
    {
      path: "src/util.rs",
      op: "rewrite",
      language: "Rust",
      edits: 1,
      diff: "@@ -1,3 +1,3 @@\n 1|fn x() {\n-2|    greet();\n+2|    salute();\n 3|}",
      firstChangedLine: 2,
      diffTruncated: false,
      diffOmitted: false,
      warnings: [],
    },
  ],
};

/** The isolated child run's envelope, verbatim from
 *  `src-tauri/src/logic/code_subagent.rs`'s `json!` construction. */
const CODE_SUBAGENT = {
  kind: "code_subagent",
  ok: true,
  task: "add a helper",
  backend: "apfs",
  answer: "Added src/helper.rs.",
  stopReason: "answered",
  rounds: 3,
  tools: [{ tool: "code_write", ok: true, elapsedMs: 12 }],
  files: [{ path: "src/helper.rs", op: "added" }],
  diff: "@@ -0,0 +1,1 @@\n+pub fn helper() {}",
  diffTruncated: false,
  elapsedMs: 1234,
  error: null,
  note: "Subagent berjalan di salinan terisolasi; workspace asli tidak tersentuh. Diff di atas adalah usulan — terapkan lewat code_edit/code_write bila mau.",
};

/** The `code_todo` envelope, verbatim from
 *  `crates/toolsets/code-tools/src/todo.rs`'s `json!` construction. */
const CODE_TODO = {
  kind: "code_todo",
  todos: [
    { content: "Read the parser entry", status: "completed", priority: "high" },
    { content: "Add the todo tool", status: "in_progress", priority: "high" },
    { content: "Wire the card", status: "pending", priority: "medium" },
    { content: "Old approach", status: "cancelled", priority: "low" },
  ],
  total: 4,
  completed: 1,
  inProgress: 1,
  pending: 1,
  cancelled: 1,
  note: "1/4 completed · 1 in progress",
};

/** The settled `code_ask` envelope, verbatim from
 *  `src-tauri/src/logic/code_ask.rs`'s `json!` construction. */
const CODE_ASK = {
  kind: "code_ask",
  askId: "ask-abc123",
  question: "Which test runner should I use?",
  options: ["vitest", "jest"],
  answer: "vitest",
  answered: true,
};

/** The `code_checkpoint` / `code_rewind` envelopes, verbatim from
 *  `src-tauri/src/logic/code_checkpoint_tools.rs`. */
const CODE_CHECKPOINT = {
  kind: "code_checkpoint",
  id: "abc123def456",
  label: "before auth refactor",
};

const CODE_REWIND = {
  kind: "code_rewind",
  restoredTo: "abc123def456",
  safetyId: "safety999000",
  files: [
    { path: "src/auth.rs", action: "restored" },
    { path: "src/new_module.rs", action: "removed" },
  ],
};

/** The `code_shell` envelopes, verbatim from
 *  `crates/toolsets/code-tools/src/shell.rs`'s `json!` construction. */
const CODE_SHELL_OK = {
  kind: "code_shell",
  command: "bun run typecheck",
  exitCode: 0,
  ok: true,
  stdout: "src/main.ts: no errors\n",
  stderr: "",
  truncated: false,
  durationMs: 4211,
};

const CODE_SHELL_FAILED = {
  kind: "code_shell",
  command: "cargo test -q",
  exitCode: 101,
  ok: false,
  stdout: "running 3 tests\n",
  stderr: "test util::tests::jail FAILED\nerror: test failed\n",
  truncated: true,
  durationMs: 980,
};

const CODE_SHELL_TIMEOUT = {
  kind: "code_shell",
  command: "bun dev",
  exitCode: null,
  ok: false,
  stdout: "listening on :5173\n",
  stderr: "",
  truncated: false,
  durationMs: 5210,
  timedOut: true,
};

describe("dispatch gate: code tools claim their output", () => {
  it.each([
    ["code_read", CODE_READ_FILE],
    ["code_read", CODE_READ_DIR],
    ["code_read", CODE_READ_SUMMARY],
    ["code_grep", CODE_GREP],
    ["code_ast_grep", CODE_AST_GREP],
    ["code_ast_edit", CODE_AST_EDIT],
    ["code_outline", CODE_OUTLINE],
    ["code_glob", CODE_GLOB],
    ["code_edit", CODE_EDIT],
    ["code_write", CODE_WRITE],
    ["code_shell", CODE_SHELL_OK],
    ["code_shell", CODE_SHELL_FAILED],
    ["code_shell", CODE_SHELL_TIMEOUT],
    ["code_subagent", CODE_SUBAGENT],
    ["code_todo", CODE_TODO],
    ["code_ask", CODE_ASK],
    ["code_checkpoint", CODE_CHECKPOINT],
    ["code_rewind", CODE_REWIND],
  ])("%s renders a card, never the fallback", (tool, payload) => {
    const node = renderStepReport(tool, JSON.stringify(payload));
    expect(node, `${tool} fell through to the generic fallback`).not.toBeNull();
  });

  it("code_read dispatches on the envelope shape (file window / dir listing)", () => {
    const file = JSON.stringify(renderStepReport("code_read", JSON.stringify(CODE_READ_FILE)));
    expect(file).toContain("src/lib.rs");
    expect(file).toContain("hello kawai");
    const dir = JSON.stringify(renderStepReport("code_read", JSON.stringify(CODE_READ_DIR)));
    expect(dir).toContain("entries");
  });

  it("a summary read shows the elision gap instead of pretending the file is short", () => {
    const html = renderToStaticMarkup(
      renderStepReport("code_read", JSON.stringify(CODE_READ_SUMMARY)) as React.ReactElement,
    );
    expect(html).toContain("21 lines elided");
    expect(html).toContain("L2–22");
    // The kept signature and the next function still render.
    expect(html).toContain("long_body");
    expect(html).toContain("pub fn short() -&gt; i32 { 1 }");
  });

  it("the ast-grep card shows the shape hit and its captures", () => {
    const html = renderToStaticMarkup(
      renderStepReport("code_ast_grep", JSON.stringify(CODE_AST_GREP)) as React.ReactElement,
    );
    expect(html).toContain("src/calls.rs:3");
    expect(html).toContain("value.max(3)");
    // Capture pills are what tell the model WHICH method matched.
    expect(html).toContain("$METHOD = max");
    expect(html).toContain("$$$ARGS");
  });

  it("the ast-edit card shows the rewrite count and the per-file diffs", () => {
    const html = renderToStaticMarkup(
      renderStepReport("code_ast_edit", JSON.stringify(CODE_AST_EDIT)) as React.ReactElement,
    );
    expect(html).toContain("2 files rewritten");
    expect(html).toContain("2 edits");
    expect(html).toContain("src/main.rs");
    expect(html).toContain("-2|    let a = greet();");
    expect(html).toContain("+2|    let a = salute();");
    expect(html).toContain("rewrite");
  });

  it("the outline card lists declarations, their ranges and their members", () => {
    const html = renderToStaticMarkup(
      renderStepReport("code_outline", JSON.stringify(CODE_OUTLINE)) as React.ReactElement,
    );
    expect(html).toContain("2 declarations of 8 lines");
    expect(html).toContain("pub struct Point");
    expect(html).toContain("1 imports omitted");
    expect(html).toContain("new");
    expect(html).toContain("L6");
  });

  it("the diff card colors added and removed lines", () => {
    const node = renderStepReport("code_edit", JSON.stringify(CODE_EDIT));
    const html = renderToStaticMarkup(node as React.ReactElement);
    expect(html).toContain("see you");
    expect(html).toContain("text-success");
    expect(html).toContain("text-destructive");
  });

  it("the grep card names the matched file", () => {
    const html = renderToStaticMarkup(renderStepReport("code_grep", JSON.stringify(CODE_GREP)) as React.ReactElement);
    expect(html).toContain("src/lib.rs:5");
    expect(html).toContain("farewell");
  });

  it("the shell card shows the command, the exit badge and both streams", () => {
    const html = renderToStaticMarkup(
      renderStepReport("code_shell", JSON.stringify(CODE_SHELL_OK)) as React.ReactElement,
    );
    expect(html).toContain("bun run typecheck");
    expect(html).toContain("exit 0");
    expect(html).toContain("no errors");
    const failed = renderToStaticMarkup(
      renderStepReport("code_shell", JSON.stringify(CODE_SHELL_FAILED)) as React.ReactElement,
    );
    expect(failed).toContain("exit 101");
    expect(failed).toContain("test util::tests::jail FAILED");
    expect(failed).toContain("output truncated");
    const timedOut = renderToStaticMarkup(
      renderStepReport("code_shell", JSON.stringify(CODE_SHELL_TIMEOUT)) as React.ReactElement,
    );
    expect(timedOut).toContain("timeout");
  });

  it("the subagent card shows its answer, backend, changed files and diff", () => {
    const html = renderToStaticMarkup(
      renderStepReport("code_subagent", JSON.stringify(CODE_SUBAGENT)) as React.ReactElement,
    );
    expect(html).toContain("Subagent");
    expect(html).toContain("apfs");
    expect(html).toContain("Added src/helper.rs.");
    expect(html).toContain("src/helper.rs · added");
    expect(html).toContain("pub fn helper() {}");
  });

  it("the todo card shows progress, statuses and the high-priority pill", () => {
    const html = renderToStaticMarkup(renderStepReport("code_todo", JSON.stringify(CODE_TODO)) as React.ReactElement);
    expect(html).toContain("Read the parser entry");
    expect(html).toContain("Add the todo tool");
    expect(html).toContain("1/4 · 25%");
    expect(html).toContain("line-through");
    expect(html).toContain("high");
  });

  it("the ask card shows the question, options and answer", () => {
    const html = renderToStaticMarkup(renderStepReport("code_ask", JSON.stringify(CODE_ASK)) as React.ReactElement);
    expect(html).toContain("Which test runner should I use?");
    expect(html).toContain("vitest");
    expect(html).toContain("jest");
  });

  it("the checkpoint and rewind cards show label, target and files", () => {
    const cp = renderToStaticMarkup(
      renderStepReport("code_checkpoint", JSON.stringify(CODE_CHECKPOINT)) as React.ReactElement,
    );
    expect(cp).toContain("before auth refactor");
    expect(cp).toContain("abc123def4");
    const rw = renderToStaticMarkup(renderStepReport("code_rewind", JSON.stringify(CODE_REWIND)) as React.ReactElement);
    expect(rw).toContain("src/auth.rs");
    expect(rw).toContain("src/new_module.rs");
    expect(rw).toContain("removed");
    expect(rw).toContain("safety999000".slice(0, 10));
  });

  it("renders through the chat registry too", () => {
    expect(renderToolOutput("code_todo", CODE_TODO)).not.toBeNull();
    expect(renderToolOutput("code_ask", CODE_ASK)).not.toBeNull();
    expect(renderToolOutput("code_checkpoint", CODE_CHECKPOINT)).not.toBeNull();
    expect(renderToolOutput("code_rewind", CODE_REWIND)).not.toBeNull();
    expect(renderToolOutput("code_read", CODE_READ_FILE)).not.toBeNull();
    expect(renderToolOutput("code_read", CODE_READ_DIR)).not.toBeNull();
    expect(renderToolOutput("code_read", CODE_READ_SUMMARY)).not.toBeNull();
    expect(renderToolOutput("code_grep", CODE_GREP)).not.toBeNull();
    expect(renderToolOutput("code_ast_grep", CODE_AST_GREP)).not.toBeNull();
    expect(renderToolOutput("code_outline", CODE_OUTLINE)).not.toBeNull();
    expect(renderToolOutput("code_glob", CODE_GLOB)).not.toBeNull();
    expect(renderToolOutput("code_edit", CODE_EDIT)).not.toBeNull();
    expect(renderToolOutput("code_write", CODE_WRITE)).not.toBeNull();
    expect(renderToolOutput("code_shell", CODE_SHELL_OK)).not.toBeNull();
    expect(renderToolOutput("code_shell", CODE_SHELL_FAILED)).not.toBeNull();
    expect(renderToolOutput("code_shell", CODE_SHELL_TIMEOUT)).not.toBeNull();
    expect(renderToolOutput("code_subagent", CODE_SUBAGENT)).not.toBeNull();
  });

  it("refuses a foreign payload instead of half-rendering it", () => {
    expect(renderCodeRead({ kind: "code_grep", matches: [] })).toBeNull();
    expect(renderCodeGrep({ kind: "code_glob", files: [] })).toBeNull();
    expect(renderCodeAstGrep({ kind: "code_grep", matches: [] })).toBeNull();
    expect(renderCodeOutline({ kind: "code_read", lines: [] })).toBeNull();
    expect(renderCodeGlob({ kind: "code_grep", matches: [] })).toBeNull();
    expect(renderCodeEdit({ kind: "code_read", lines: [] })).toBeNull();
    expect(renderCodeWrite({ kind: "code_edit", files: [] })).toBeNull();
    expect(renderCodeShell({ kind: "code_write", stats: {} })).toBeNull();
    expect(renderCodeSubagent({ kind: "code_write", path: "x" })).toBeNull();
    expect(renderCodeTodo({ kind: "code_read", lines: [] })).toBeNull();
    expect(renderCodeAsk({ kind: "code_todo", todos: [] })).toBeNull();
    expect(renderCodeCheckpoint({ kind: "code_ask", question: "?" })).toBeNull();
    expect(renderCodeRewind({ kind: "code_checkpoint", id: "x" })).toBeNull();
  });
});

/** Memory write envelopes, verbatim from `crates/foundation/memory/src/tools.rs`. */
const MEMORY_SAVED = {
  kind: "memory_saved",
  memoryId: "mem-4f2a9c1b7d3e",
  memoryKind: "preference",
  title: "Laporan bulanan dalam IDR",
  namespace: "general",
  pinned: false,
};

const MEMORY_FORGOTTEN = {
  kind: "memory_forgotten",
  memoryId: "mem-4f2a9c1b7d3e",
  deleted: true,
  note: "Removed from long-term memory.",
};

const MEMORY_FORGET_MISS = {
  kind: "memory_forgotten",
  memoryId: "mem-missing",
  deleted: false,
  note: "No memory with that id — run memory_search first to get the right handle.",
};

describe("dispatch gate: memory writes claim their output", () => {
  it.each([
    ["memory_save", MEMORY_SAVED],
    ["memory_forget", MEMORY_FORGOTTEN],
    ["memory_forget", MEMORY_FORGET_MISS],
  ])("%s renders a card, never the fallback", (tool, payload) => {
    const node = renderStepReport(tool, JSON.stringify(payload));
    expect(node, `${tool} fell through to the generic fallback`).not.toBeNull();
  });

  it("memory_save names the stored fact and its handle", () => {
    const html = renderToStaticMarkup(MemorySavedView({ data: MEMORY_SAVED }) as React.ReactElement);
    expect(html).toContain("Laporan bulanan dalam IDR");
    expect(html).toContain("mem-4f2a9c1b7d3e");
    expect(html).toContain("preference");
  });

  it("memory_forget distinguishes a real delete from a miss", () => {
    expect(renderToStaticMarkup(MemoryForgottenView({ data: MEMORY_FORGOTTEN }) as React.ReactElement)).toContain(
      "Forgotten",
    );
    expect(renderToStaticMarkup(MemoryForgottenView({ data: MEMORY_FORGET_MISS }) as React.ReactElement)).toContain(
      "Nothing to forget",
    );
  });

  it("refuses a foreign payload instead of half-rendering it", () => {
    expect(MemorySavedView({ data: { ...MEMORY_SAVED, kind: "memory_forgotten" } })).toBeNull();
    expect(MemoryForgottenView({ data: { ...MEMORY_FORGOTTEN, kind: "memory_saved" } })).toBeNull();
  });
});
// ── computer use (builtin.computer) ─────────────────────────────────────────
// Fixtures shaped from logic/computer.rs: the op envelope flattens the
// agent-desktop data (snake_case: ref_count, snapshot_id, disposition) under
// the flat kind tag. Renderers are imported directly for the chat-registry
// anti-drift checks, the same way the accounting/memory blocks do.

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

const COMPUTER_SNAPSHOT = {
  kind: "computer_snapshot",
  ok: true,
  command: "snapshot",
  app: "Finder",
  ref_count: 3,
  snapshot_id: "s8f3k2p9",
  complete: true,
  tree: {
    role: "window",
    name: "Downloads",
    ref_id: "@s8f3k2p9:e1",
    states: ["focused"],
    available_actions: ["Click"],
    children: [
      {
        role: "treeitem",
        name: "Documents",
        ref_id: "@s8f3k2p9:e8",
        states: [],
        available_actions: ["Click"],
        children: [],
      },
    ],
  },
};

const COMPUTER_ACTION = {
  kind: "computer_action",
  ok: true,
  command: "click",
  action: "click",
  disposition: { delivery: "delivered_verified", retry: "unsafe" },
  steps: [{ label: "click", outcome: "satisfied", verified: true }],
  post_state: { role: "button", states: ["enabled"], value: null, enabled: true, hidden: false },
};

const COMPUTER_ACTION_STALE = {
  kind: "computer_action",
  ok: false,
  command: "click",
  code: "STALE_REF",
  message: "The element behind @s8f3k2p9:e8 is gone.",
  suggestion: "Take a new snapshot and act on one of its refs.",
  disposition: { delivery: "not_delivered", retry: "safe" },
};

/** A successful action whose first attempt hit STALE_REF and was recovered by
 *  re-identifying the element in a fresh snapshot (logic/computer.rs
 *  `with_stale_ref_retry`). */
const COMPUTER_ACTION_RETRIED = {
  ...COMPUTER_ACTION,
  auto_retried: true,
  retried_from_ref: "@s8f3k2p9:e8",
};

const COMPUTER_APPS = {
  kind: "computer_apps",
  ok: true,
  command: "list_apps",
  apps: [
    { name: "Finder", pid: 412, bundle_id: "com.apple.finder" },
    { name: "Slack", pid: 900 },
  ],
  complete: true,
};

const COMPUTER_WINDOWS = {
  kind: "computer_windows",
  ok: true,
  command: "list_windows",
  windows: [
    { id: "w-1", title: "Downloads", app: "Finder", pid: 412, state: "focused" },
    { id: "w-2", title: "#general", app: "Slack", pid: 900 },
  ],
};

const COMPUTER_DISPLAYS = {
  kind: "computer_displays",
  ok: true,
  command: "list_displays",
  displays: [
    { id: "main", bounds: { x: 0, y: 0, width: 1728, height: 1117 }, is_primary: true, scale: 2 },
    { id: "side", bounds: { x: 1728, y: 0, width: 2560, height: 1440 }, is_primary: false, scale: 1 },
  ],
};

const COMPUTER_NOTIFICATIONS = {
  kind: "computer_notifications",
  ok: true,
  command: "list_notifications",
  count: 2,
  notifications: [
    { index: 0, app_name: "Slack", title: "#general", body: "3 new messages" },
    { index: 1, app_name: "Calendar", title: "Standup in 10 minutes", actions: ["Snooze", "Dismiss"] },
  ],
};

const COMPUTER_NOTIFICATION_DISMISSED = {
  kind: "computer_notifications",
  ok: true,
  command: "dismiss_notification",
  disposition: { delivery: "delivered_verified", retry: "unsafe" },
  dismissed: { index: 0, app_name: "Slack", title: "#general" },
};

const COMPUTER_NOTIFICATIONS_ALL = {
  kind: "computer_notifications",
  ok: true,
  command: "dismiss_all_notifications",
  disposition: { delivery: "delivered_unverified", retry: "unsafe" },
  dismissed_count: 3,
  failed_count: 1,
  failures: ["Calendar: notification vanished mid-dismiss"],
};

const COMPUTER_STATUS = {
  kind: "computer_status",
  ok: true,
  command: "status",
  supported: true,
  platform: "macos",
  session: "kawai-1234-1763500000000",
  accessibility: { state: "granted" },
  screenRecording: { state: "denied", suggestion: "Open System Settings → Screen Recording." },
  automation: { state: "unknown" },
};

const COMPUTER_PERMISSIONS = {
  kind: "computer_permissions",
  ok: true,
  command: "permissions",
  platform: "macos",
  accessibility: { state: "granted" },
  screen_recording: { state: "not_required" },
  automation: { state: "granted" },
};

const COMPUTER_FIND = {
  kind: "computer_find",
  ok: true,
  command: "find",
  matches: [
    {
      ref_id: "@s8f3k2p9:e3",
      role: "button",
      name: "Save",
      states: ["enabled"],
      interactive: true,
      path: ["window", "Save"],
    },
  ],
  total_matches: 1,
  truncated: false,
  snapshot_id: "s8f3k2p9",
};

const COMPUTER_WAIT = {
  kind: "computer_wait",
  ok: true,
  command: "wait",
  found: true,
  text: "Done",
  ref: "@s8f3k2p9:e5",
  role: "statictext",
  snapshot_id: "s8f3k2p9",
  elapsed_ms: 120,
};

const COMPUTER_LAUNCH = {
  kind: "computer_launch",
  ok: true,
  command: "launch",
  app: "Safari",
  pid: 1234,
  window: { id: "w-9", title: "Start", app: "Safari", pid: 1234 },
  renderer: "chromium",
  disposition: { delivery: "delivered_verified", retry: "safe" },
  focus_returned: true,
};

const COMPUTER_FORM_ACTION = {
  ...COMPUTER_ACTION,
  command: "form_action",
  action: "check",
};

const COMPUTER_CLOSE_APP = {
  kind: "computer_action",
  ok: true,
  command: "close_app",
  action: "close_app",
  app: "Notes",
  method: "graceful",
  disposition: { delivery: "delivered_verified", retry: "unsafe" },
};

const COMPUTER_CLIPBOARD_TEXT = {
  kind: "computer_clipboard",
  ok: true,
  command: "clipboard_get",
  type: "text",
  text: "invoice-2026-12.pdf",
};

const COMPUTER_CLIPBOARD_EMPTY = {
  kind: "computer_clipboard",
  ok: true,
  command: "clipboard_get",
  type: "image",
  found: false,
};

const COMPUTER_CLIPBOARD_SET = {
  kind: "computer_clipboard",
  ok: true,
  command: "clipboard_set",
  type: "text",
  action: "clipboard-set",
  disposition: { delivery: "delivered_unverified", retry: "unsafe" },
  steps: [{ label: "clipboard_write", mechanism: "semantic_api", outcome: "succeeded" }],
  target: { kind: "clipboard" },
};

const COMPUTER_CLIPBOARD_CLEAR = {
  kind: "computer_clipboard",
  ok: true,
  command: "clipboard_clear",
  action: "clipboard-clear",
  disposition: { delivery: "delivered_unverified", retry: "unsafe" },
  steps: [{ label: "clipboard_write", mechanism: "semantic_api", outcome: "succeeded" }],
  target: { kind: "clipboard" },
};

const COMPUTER_DISPATCHABLE: [string, unknown][] = [
  ["computer_snapshot", COMPUTER_SNAPSHOT],
  ["computer_find", COMPUTER_FIND],
  ["computer_wait", COMPUTER_WAIT],
  ["computer_launch", COMPUTER_LAUNCH],
  ["computer_close_app", COMPUTER_CLOSE_APP],
  ["computer_click", COMPUTER_ACTION],
  ["computer_type", COMPUTER_ACTION],
  ["computer_set_value", COMPUTER_ACTION],
  ["computer_form_action", COMPUTER_FORM_ACTION],
  ["computer_key", COMPUTER_ACTION],
  ["computer_scroll", COMPUTER_ACTION],
  ["computer_focus_window", COMPUTER_ACTION],
  ["computer_window", COMPUTER_ACTION],
  ["computer_hover", COMPUTER_ACTION],
  ["computer_list_apps", COMPUTER_APPS],
  ["computer_list_windows", COMPUTER_WINDOWS],
  ["computer_list_displays", COMPUTER_DISPLAYS],
  ["computer_list_notifications", COMPUTER_NOTIFICATIONS],
  ["computer_dismiss_notification", COMPUTER_NOTIFICATION_DISMISSED],
  ["computer_dismiss_all_notifications", COMPUTER_NOTIFICATIONS_ALL],
  ["computer_status", COMPUTER_STATUS],
  ["computer_permissions", COMPUTER_PERMISSIONS],
  ["computer_clipboard_get", COMPUTER_CLIPBOARD_TEXT],
  ["computer_clipboard_get", COMPUTER_CLIPBOARD_EMPTY],
  ["computer_clipboard_set", COMPUTER_CLIPBOARD_SET],
  ["computer_clipboard_clear", COMPUTER_CLIPBOARD_CLEAR],
];

describe("dispatch gate: every computer tool claims its output", () => {
  it.each(COMPUTER_DISPATCHABLE)("%s renders a card, never the fallback", (tool, payload) => {
    const node = renderStepReport(tool, JSON.stringify(payload));
    expect(node, `${tool} fell through to the generic fallback`).not.toBeNull();
  });

  it("a failed action still renders as its card (never raw JSON)", () => {
    const node = renderStepReport("computer_click", JSON.stringify(COMPUTER_ACTION_STALE));
    expect(node, "STALE_REF envelope fell through to the fallback").not.toBeNull();
    expect(JSON.stringify(node)).toContain("STALE_REF");
  });

  it("computer_snapshot renders through the chat registry too", () => {
    expect(renderComputerSnapshot(COMPUTER_SNAPSHOT)).not.toBeNull();
  });

  it("computer_action renders through the chat registry too", () => {
    expect(renderComputerAction(COMPUTER_ACTION)).not.toBeNull();
    expect(renderComputerAction(COMPUTER_ACTION_STALE)).not.toBeNull();
  });

  it("an auto-recovered action names the stale ref it recovered from", () => {
    const node = renderComputerAction(COMPUTER_ACTION_RETRIED);
    expect(node).not.toBeNull();
    expect(JSON.stringify(node)).toContain("@s8f3k2p9:e8");
  });

  it("computer apps and windows render through the chat registry too", () => {
    expect(renderComputerApps(COMPUTER_APPS)).not.toBeNull();
    expect(renderComputerWindows(COMPUTER_WINDOWS)).not.toBeNull();
    expect(renderComputerDisplays(COMPUTER_DISPLAYS)).not.toBeNull();
  });

  it("notification cards read the list, one dismissal and a bulk dismissal", () => {
    const list = renderToStaticMarkup(renderComputerNotifications(COMPUTER_NOTIFICATIONS) as React.ReactElement);
    expect(list).toContain("#general");
    expect(list).toContain("Standup in 10 minutes");
    expect(list).toContain("#0");
    const one = renderToStaticMarkup(
      renderComputerNotifications(COMPUTER_NOTIFICATION_DISMISSED) as React.ReactElement,
    );
    expect(one).toContain("Dismissed");
    const all = renderToStaticMarkup(renderComputerNotifications(COMPUTER_NOTIFICATIONS_ALL) as React.ReactElement);
    expect(all).toContain("Dismissed");
    expect(all).toContain("Calendar");
  });

  it("status and permissions render through the chat registry too", () => {
    expect(renderComputerStatus(COMPUTER_STATUS)).not.toBeNull();
    expect(renderComputerPermissions(COMPUTER_PERMISSIONS)).not.toBeNull();
  });

  it("find, wait, and launch render through the chat registry too", () => {
    expect(renderComputerFind(COMPUTER_FIND)).not.toBeNull();
    expect(renderComputerWait(COMPUTER_WAIT)).not.toBeNull();
    expect(renderComputerLaunch(COMPUTER_LAUNCH)).not.toBeNull();
  });

  it("clipboard_get shows the read content and an empty-format verdict", () => {
    const readHtml = renderToStaticMarkup(renderComputerClipboard(COMPUTER_CLIPBOARD_TEXT) as React.ReactElement);
    expect(readHtml).toContain("clipboard_get");
    expect(readHtml).toContain("text");
    expect(readHtml).toContain("invoice-2026-12.pdf");
    const emptyHtml = renderToStaticMarkup(renderComputerClipboard(COMPUTER_CLIPBOARD_EMPTY) as React.ReactElement);
    expect(emptyHtml).toContain("Empty");
    expect(emptyHtml).toContain("Nothing on the clipboard");
    expect(renderComputerClipboard(COMPUTER_CLIPBOARD_SET)).not.toBeNull();
    expect(renderComputerClipboard(COMPUTER_CLIPBOARD_CLEAR)).not.toBeNull();
    expect(renderComputerClipboard({ kind: "computer_action" })).toBeNull();
  });

  it("permission cards expose request/guide actions only when a grant is missing", () => {
    const missing = renderToStaticMarkup(renderComputerStatus(COMPUTER_STATUS) as React.ReactElement);
    expect(missing).toContain("Request access");
    expect(missing).toContain("Open guide");
    const complete = renderToStaticMarkup(
      renderComputerStatus({
        ...COMPUTER_STATUS,
        screenRecording: { state: "granted" },
        automation: { state: "not_required" },
      }) as React.ReactElement,
    );
    expect(complete).not.toContain("Request access");
    expect(complete).not.toContain("Open guide");

    const deniedPermissions = renderToStaticMarkup(
      renderComputerPermissions({
        ...COMPUTER_PERMISSIONS,
        accessibility: { state: "denied", suggestion: "Open System Settings." },
      }) as React.ReactElement,
    );
    expect(deniedPermissions).toContain("Request access");
    expect(deniedPermissions).toContain("Open guide");

    const deniedAction = renderToStaticMarkup(
      renderComputerAction({
        ...COMPUTER_ACTION_STALE,
        code: "PERM_DENIED",
        message: "Accessibility permission was denied.",
      }) as React.ReactElement,
    );
    expect(deniedAction).toContain("Request access");
  });

  it("refuses a foreign payload instead of half-rendering it", () => {
    expect(renderComputerSnapshot({ kind: "media_rig" })).toBeNull();
    expect(renderComputerAction({ kind: "computer_snapshot" })).toBeNull();
    expect(renderComputerApps({ kind: "computer_windows" })).toBeNull();
    expect(renderComputerFind({ kind: "computer_wait" })).toBeNull();
    expect(renderComputerWait({ kind: "computer_find" })).toBeNull();
    expect(renderComputerLaunch({ kind: "computer_action" })).toBeNull();
    expect(renderComputerDisplays({ kind: "computer_windows" })).toBeNull();
    expect(renderComputerNotifications({ kind: "computer_action" })).toBeNull();
  });
});

/** Producer-captured envelopes from `src-tauri/src/logic/code_vibe.rs`. */
const VIBE_SPAWN = {
  kind: "code_vibe_spawn",
  id: "w1",
  name: "builder",
  tier: "fast",
  ok: true,
  state: "done",
  answer: "created a.txt",
  files: ["a.txt"],
  changedFiles: [{ path: "a.txt", created: true }],
  verifiedFiles: ["a.txt"],
  rounds: 2,
  elapsedMs: 840,
  note: "Mode Vibe: director hanya membaca dan memverifikasi; semua perubahan dilakukan worker.",
};

const VIBE_SEND = { ...VIBE_SPAWN, kind: "code_vibe_send", id: "w2", name: "reviewer", tier: "good" };

const VIBE_WORKER = {
  id: "w1",
  name: "builder",
  tier: "fast",
  state: "done",
  turns: 2,
  files: ["a.txt", "src/lib.rs"],
  lastBrief: "create a.txt",
  answer: "created a.txt",
  elapsedMs: 840,
};

const VIBE_LIST = { kind: "code_vibe_list", workers: [VIBE_WORKER], note: VIBE_SPAWN.note };
const VIBE_WAIT = { kind: "code_vibe_wait", workers: [VIBE_WORKER], timeoutMs: null, note: VIBE_SPAWN.note };
const VIBE_KILL = { kind: "code_vibe_kill", session: "w1", killed: true, note: VIBE_SPAWN.note };

describe("dispatch gate: vibe worker controls claim their output", () => {
  it.each([
    ["vibe_spawn", VIBE_SPAWN],
    ["vibe_send", VIBE_SEND],
    ["vibe_list", VIBE_LIST],
    ["vibe_wait", VIBE_WAIT],
    ["vibe_kill", VIBE_KILL],
  ])("%s renders a card, never the fallback", (tool, payload) => {
    const node = renderStepReport(tool, JSON.stringify(payload));
    expect(node, `${tool} fell through to the generic fallback`).not.toBeNull();
  });

  it("shows the worker name, tier, changed files and answer", () => {
    const html = renderToStaticMarkup(renderStepReport("vibe_spawn", JSON.stringify(VIBE_SPAWN)) as React.ReactElement);
    expect(html).toContain("builder");
    expect(html).toContain("fast");
    expect(html).toContain("a.txt");
    expect(html).toContain("created a.txt");
    expect(html).toContain("verified a.txt");
  });

  it("refuses a foreign kind instead of half-rendering it", () => {
    expect(renderVibeSpawn({ kind: "code_vibe_send" })).toBeNull();
    expect(renderVibeKill({ kind: "code_vibe_list" })).toBeNull();
  });
});
