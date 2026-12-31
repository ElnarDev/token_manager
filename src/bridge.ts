import { invoke as tauriInvoke } from "@tauri-apps/api/core";

// Dentro de Tauri se usa el backend real. En el navegador (npm run dev) se simula
// con datos de ejemplo para poder desarrollar la interfaz sin la app de escritorio.
const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

const CONFIG_KEY = "token-manager-mock-config";
const GITHUB_KEY = "token-manager-mock-github-accounts";

function mockAccounts(): string[] {
  try {
    const raw = JSON.parse(localStorage.getItem(GITHUB_KEY) ?? "[]");
    return Array.isArray(raw) ? raw : [];
  } catch {
    return [];
  }
}

function saveMockAccounts(accounts: string[]): void {
  localStorage.setItem(GITHUB_KEY, JSON.stringify(accounts));
}

const catalog = [
  ["big-pickle", "Big Pickle", "opencode", 200000],
  ["deepseek-v4-flash-free", "DeepSeek V4 Flash Free", "opencode", 300000],
  ["minimax-m2.5-free", "MiniMax M2.5 Free", "opencode", 300000],
  ["nemotron-free", "Nemotron Free", "opencode", 262144],
].map(([id, name, provider, context]) => ({
  id,
  name,
  provider,
  free: true,
  context,
  max_input: context,
  max_output: 32000,
  price_input: 0,
  price_output: 0,
}));

function defaultConfig() {
  return {
    pool_daily_requests: 200,
    pool_daily_tokens: 0,
    copilot_monthly_credits: 300,
    models: Object.fromEntries(catalog.map((m) => [m.id, { daily_requests: 0, daily_tokens: 0, enabled: true }])),
    catalog,
    catalog_updated_at: new Date().toISOString(),
  };
}

function loadConfig() {
  const raw = localStorage.getItem(CONFIG_KEY);
  return raw ? JSON.parse(raw) : defaultConfig();
}

const totals = (requests: number) => ({
  requests,
  input: requests * 1200,
  output: requests * 300,
  reasoning: 0,
  cache_read: 0,
  cache_write: 0,
  total: requests * 1500,
  cost: 0,
});

function overview(period: string) {
  const cfg = loadConfig();
  const scale = { day: 1, week: 5, month: 20, session: 1 }[period as "day"] ?? 1;
  const models = catalog.map((m, i) => {
    const requests = (i + 1) * 3 * scale;
    const limit = cfg.models[m.id]?.daily_requests ?? 0;
    return {
      model_id: m.id,
      name: m.name,
      provider: m.provider,
      usage: totals(requests),
      limit_requests: limit,
      remaining_requests: limit ? Math.max(limit - requests, 0) : 0,
      percent: limit ? (requests / limit) * 100 : 0,
    };
  });
  const used = models.reduce((s, m) => s + m.usage.requests, 0);
  const poolLimit = cfg.pool_daily_requests;
  const now = new Date();
  const nextReset = new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate() + 1));
  return {
    period,
    from: now.toISOString(),
    to: now.toISOString(),
    next_reset: nextReset.toISOString(),
    session_id: "mock-session",
    totals: totals(used),
    models,
    pool: {
      model_id: "pool",
      name: "Pool gratuito compartido",
      provider: "opencode",
      usage: totals(used),
      limit_requests: poolLimit,
      remaining_requests: Math.max(poolLimit - used, 0),
      percent: poolLimit ? (used / poolLimit) * 100 : 0,
    },
    db_path: "(datos simulados en navegador)",
    notice: "Datos simulados: estás en el navegador, sin la app de escritorio.",
  };
}

function copilotUsage(period: string) {
  const now = new Date().toISOString();
  return {
    username: "mock-user",
    period,
    period_from: now,
    period_to: now,
    cycle_from: now,
    cycle_to: now,
    period_supported: true,
    period_models: [{ model: "GPT-5 mini", credits: 12.5 }],
    monthly_models: [
      { model: "GPT-5 mini", credits: 42.25 },
      { model: "Claude Sonnet", credits: 80 },
    ],
  };
}

async function mockInvoke(cmd: string, args: Record<string, unknown> = {}): Promise<unknown> {
  switch (cmd) {
    case "load_config":
      return loadConfig();
    case "save_config":
      localStorage.setItem(CONFIG_KEY, JSON.stringify(args.config));
      return null;
    case "get_overview":
      return overview(String(args.period));
    case "get_kiro_usage":
      return {
        plan: "KIRO PRO",
        used: 686.8,
        limit: 1000,
        reset_date: "2027-01-01T00:00:00Z",
        updated_at: new Date().toISOString().slice(0, 19).replace("T", " "),
      };
    case "github_is_connected":
      return mockAccounts().length > 0;
    case "github_accounts":
      return mockAccounts();
    case "get_copilot_usage":
      return copilotUsage(String(args.period));
    case "github_login_start":
      return { device_code: "mock", user_code: "ABCD-1234", verification_uri: "https://github.com/login/device", interval: 3, expires_in: 900 };
    case "github_login_poll": {
      const accounts = mockAccounts();
      const username = `mock-user-${accounts.length + 1}`;
      saveMockAccounts([...accounts, username]);
      return { status: "ok", username, interval: null };
    }
    case "get_copilot_quotas":
      return mockAccounts().map((username, i) => ({
        username,
        error: null,
        quota: {
          username,
          email: `${username}@example.com`,
          plan: "individual",
          sku: i === 0 ? "free_educational_quota" : "free_limited_copilot",
          reset_date: "2027-01-01T00:00:00.000Z",
          quotas: [{ name: "chat", entitlement: 300, remaining: 300 - (i === 0 ? 42 : 10), percent_used: i === 0 ? 14 : 3.3, unlimited: false }],
        },
      }));
    case "github_remove_account":
      saveMockAccounts(mockAccounts().filter((a) => a !== args.username));
      return null;
    case "connect_github":
      saveMockAccounts([...mockAccounts(), "mock-user"]);
      return "mock-user";
    case "disconnect_github":
      saveMockAccounts([]);
      return null;
    case "refresh_catalog": {
      const cfg = loadConfig();
      cfg.catalog_updated_at = new Date().toISOString();
      localStorage.setItem(CONFIG_KEY, JSON.stringify(cfg));
      return cfg.catalog.length;
    }
    default:
      throw new Error(`Comando simulado no implementado: ${cmd}`);
  }
}

const DEV_SERVER = "http://127.0.0.1:1421";

// Navegador: intenta el servidor de desarrollo de la app (datos reales).
// Si no está corriendo (fetch falla), cae a los datos simulados.
async function browserInvoke(cmd: string, args?: Record<string, unknown>): Promise<unknown> {
  let response: Response;
  try {
    response = await fetch(`${DEV_SERVER}/invoke/${cmd}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(args ?? {}),
    });
  } catch {
    return mockInvoke(cmd, args);
  }
  const data = await response.json();
  if (!response.ok) throw data;
  return data;
}

export function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  return (inTauri ? tauriInvoke<T>(cmd, args) : browserInvoke(cmd, args)) as Promise<T>;
}
