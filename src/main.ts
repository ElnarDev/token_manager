import { invoke } from "./bridge";
import "./styles.css";

type Period = "day" | "week" | "month" | "session";

interface Totals {
  requests: number;
  input: number;
  output: number;
  reasoning: number;
  cache_read: number;
  cache_write: number;
  total: number;
  cost: number;
}

interface ModelUsage {
  model_id: string;
  name: string;
  provider: string;
  usage: Totals;
  limit_requests: number;
  remaining_requests: number;
  percent: number;
}

interface PoolUsage extends ModelUsage {
  model_id: string;
}

interface Overview {
  period: Period;
  from: string;
  to: string;
  next_reset: string | null;
  session_id: string | null;
  totals: Totals;
  models: ModelUsage[];
  pool: PoolUsage;
  db_path: string;
  notice: string;
}

interface CatalogModel {
  id: string;
  name: string;
  provider: string;
  free: boolean;
  context: number;
  max_input: number;
  max_output: number;
  price_input: number;
  price_output: number;
}

interface ModelLimit {
  daily_requests: number;
  daily_tokens: number;
  enabled: boolean;
}

interface AppConfig {
  pool_daily_requests: number;
  pool_daily_tokens: number;
  copilot_monthly_credits: number;
  models: Record<string, ModelLimit>;
  catalog: CatalogModel[];
  catalog_updated_at: string | null;
}

interface ModelCreditUsage {
  model: string;
  credits: number;
}

interface CopilotUsage {
  username: string;
  period: Period;
  period_from: string;
  period_to: string;
  cycle_from: string;
  cycle_to: string;
  period_supported: boolean;
  period_models: ModelCreditUsage[];
  monthly_models: ModelCreditUsage[];
}

interface QuotaItem {
  name: string;
  entitlement: number;
  remaining: number;
  percent_used: number;
  unlimited: boolean;
}

interface CopilotQuota {
  username: string | null;
  email: string | null;
  plan: string;
  sku: string | null;
  reset_date: string | null;
  quotas: QuotaItem[];
}

interface AccountQuota {
  username: string;
  quota: CopilotQuota | null;
  error: string | null;
}

interface DeviceLogin {
  device_code: string;
  user_code: string;
  verification_uri: string;
  interval: number;
  expires_in: number;
}

interface LoginPoll {
  status: "pending" | "slow_down" | "ok";
  username: string | null;
  interval: number | null;
}

interface KiroUsage {
  plan: string;
  used: number;
  limit: number;
  reset_date: string | null;
  updated_at: string;
}

const app = document.querySelector<HTMLDivElement>("#app")!;
let period: Period = "day";
let config: AppConfig | null = null;
let overview: Overview | null = null;
let copilotUsage: CopilotUsage | null = null;
let copilotError: string | null = null;
let githubConnected = false;
let busy = false;

const nf = new Intl.NumberFormat("es-ES");
const creditFormatter = new Intl.NumberFormat("es-ES", { maximumFractionDigits: 2 });
const fmt = (n: number): string => nf.format(Math.round(n));
const fmtPct = (n: number): string => `${n.toFixed(1)}%`;
const fmtCredits = (n: number): string => creditFormatter.format(n);
const escapeHtml = (s: string): string =>
  s.replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]!);

const periodLabels: Record<Period, string> = {
  day: "Día UTC",
  week: "Semana UTC",
  month: "Mes",
  session: "Sesión actual",
};

function shell(): string {
  const tabs = (Object.keys(periodLabels) as Period[])
    .map(
      (p) =>
        `<button class="tab ${p === period ? "active" : ""}" data-period="${p}">${periodLabels[p]}</button>`,
    )
    .join("");

  return `
    <header>
      <div>
        <h1>Token Manager</h1>
        <p class="sub">Uso y límites de OpenCode y GitHub Copilot</p>
      </div>
      <button id="refresh-catalog" class="ghost">Actualizar catálogo</button>
    </header>
    <nav>${tabs}</nav>
    <div id="notice"></div>
    <main>
      <section class="panel">
        <div class="panel-head">
          <h2>Cuota de uso</h2>
        </div>
        <div id="kiro-quota"></div>
        <div id="copilot-quota" class="quota-block"></div>
      </section>
      <section class="panel">
        <div class="panel-head">
          <h2>Consumo por modelo y suscripción</h2>
          <div class="chart-toolbar">
            <span id="chart-range" class="muted"></span>
            <button id="refresh-usage" class="ghost">Actualizar consumo</button>
          </div>
        </div>
        <div id="usage-chart" class="usage-groups"></div>
      </section>
      <section id="summary" class="cards"></section>
      <section class="panel">
        <div class="panel-head">
          <h2>Límites configurados</h2>
          <button id="save-limits" class="primary">Guardar límites</button>
        </div>
        <div id="limits" class="limit-groups"></div>
      </section>
      <section class="panel">
        <div class="panel-head">
          <h2>Consumo por modelo</h2>
          <span id="range" class="muted"></span>
        </div>
        <div class="table-wrap"><table id="usage"></table></div>
      </section>
    </main>
    <footer><span id="status" class="muted"></span></footer>
  `;
}

function renderNotice(): void {
  const el = document.querySelector<HTMLDivElement>("#notice")!;
  if (!overview) return;
  el.innerHTML = `<div class="alert"><strong>Aviso:</strong> ${escapeHtml(overview.notice)}</div>`;
}

function renderSummary(): void {
  const el = document.querySelector<HTMLDivElement>("#summary")!;
  if (!overview) {
    el.innerHTML = `<article class="card"><span>OpenCode</span><strong class="small-strong">Sin datos</strong><small>Revisa que la base de datos de OpenCode esté disponible.</small></article>`;
    return;
  }
  const { totals, pool, next_reset, session_id } = overview;
  const remaining = Math.max(0, pool.limit_requests - pool.usage.requests);
  const reset = next_reset ? new Date(next_reset).toLocaleString("es-ES") : "—";
  el.innerHTML = `
    <article class="card accent">
      <span>Solicitudes restantes hoy (pool free)</span>
      <strong>${fmt(remaining)}</strong>
      <small>de ${fmt(pool.limit_requests)} · ${fmtPct(pool.percent)} usado hoy</small>
    </article>
    <article class="card">
      <span>Solicitudes del periodo</span>
      <strong>${fmt(totals.requests)}</strong>
      <small>llamadas al modelo</small>
    </article>
    <article class="card">
      <span>Tokens procesados</span>
      <strong>${fmt(totals.total)}</strong>
      <small>in ${fmt(totals.input)} · out ${fmt(totals.output)} · caché ${fmt(totals.cache_read)}</small>
    </article>
    <article class="card">
      <span>Próximo reinicio</span>
      <strong class="small-strong">${escapeHtml(reset)}</strong>
      <small>${period === "session" && session_id ? `Sesión ${escapeHtml(session_id.slice(-8))}` : `Ventana ${periodLabels[period]}`}</small>
    </article>
  `;
  const range = document.querySelector<HTMLSpanElement>("#range")!;
  range.textContent = `${new Date(overview.from).toLocaleString("es-ES")} → ${new Date(overview.to).toLocaleString("es-ES")}`;
}

let kiroUsage: KiroUsage | null = null;
let kiroError: string | null = null;

function renderKiro(): void {
  const el = document.querySelector<HTMLDivElement>("#kiro-quota")!;
  if (!kiroUsage) {
    el.innerHTML = `<p class="muted">${escapeHtml(kiroError ?? "Sin datos de Kiro.")}</p>`;
    return;
  }
  const { plan, used, limit, reset_date, updated_at } = kiroUsage;
  const percent = limit > 0 ? Math.min(100, (used / limit) * 100) : 0;
  const tone = percent >= 90 ? "danger" : percent >= 70 ? "warn" : "ok";
  const reset = reset_date
    ? new Date(reset_date).toLocaleDateString("es-ES", { day: "2-digit", month: "2-digit", timeZone: "UTC" })
    : "—";
  el.innerHTML = `
    <div class="kiro-head">
      <span class="kiro-name">Kiro <span class="badge">${escapeHtml(plan)}</span></span>
      <span class="muted">Reinicia el ${escapeHtml(reset)}</span>
    </div>
    <div class="kiro-progress">
      <div class="bar quota-bar"><div class="fill ${tone}" style="width:${percent}%"></div></div>
      <strong class="kiro-percent ${tone}-text">${fmtPct(percent)}</strong>
    </div>
    <small class="muted">${fmtCredits(used)} usados / ${fmtCredits(limit)} cubiertos en el plan · última lectura de Kiro: ${escapeHtml(updated_at)}</small>
  `;
}

let copilotQuotas: AccountQuota[] = [];
let copilotQuotaError: string | null = null;
let deviceLogin: DeviceLogin | null = null;
let loginMessage: string | null = null;
let loginTimer: number | undefined;

// Traduce el plan y el SKU de GitHub a un nombre legible (Free, Student, Pro…).
function copilotPlanLabel(plan: string, sku: string | null): string {
  const p = plan.toLowerCase();
  const s = (sku ?? "").toLowerCase();
  if (p === "enterprise") return "Enterprise";
  if (p === "business") return "Business";
  if (s.includes("educational") || s.includes("student")) return "Student";
  if (s.includes("pro_plus") || s.includes("pro+") || s.includes("plus")) return "Pro+";
  if (s.includes("free") || s.includes("limited")) return "Free";
  if (s.includes("subscriber") || s.includes("pro") || s.includes("trial")) return s.includes("trial") ? "Pro (prueba)" : "Pro";
  return sku || plan;
}

function renderCopilotQuota(): void {
  const el = document.querySelector<HTMLDivElement>("#copilot-quota")!;
  if (deviceLogin) {
    el.innerHTML = `
      <div class="kiro-head"><span class="kiro-name">GitHub Copilot</span></div>
      <p>Escribe este código en <a href="${escapeHtml(deviceLogin.verification_uri)}" target="_blank" rel="noreferrer">${escapeHtml(deviceLogin.verification_uri)}</a>:</p>
      <p class="device-code">${escapeHtml(deviceLogin.user_code)}</p>
      <small class="muted">Esperando la autorización en GitHub…</small>
      <div class="github-actions"><button id="cancel-login" class="ghost">Cancelar</button></div>
    `;
    document.querySelector<HTMLButtonElement>("#cancel-login")!.addEventListener("click", cancelLogin);
    return;
  }
  if (copilotQuotas.length === 0) {
    el.innerHTML = `
      <div class="kiro-head"><span class="kiro-name">GitHub Copilot</span></div>
      <p class="muted">${escapeHtml(loginMessage ?? copilotQuotaError ?? "Inicia sesión con GitHub para ver tu cuota de Copilot. Solo hace falta la primera vez.")}</p>
      <div class="github-actions"><button id="login-github" class="primary">Iniciar sesión con GitHub</button></div>
    `;
    document.querySelector<HTMLButtonElement>("#login-github")!.addEventListener("click", () => void startGitHubLogin());
    return;
  }
  const accounts = copilotQuotas.map(renderCopilotAccount).join("");
  const listError = copilotQuotaError
    ? `<p class="muted">${escapeHtml(copilotQuotaError)}</p>`
    : "";
  const hint = loginMessage ? `<p class="muted">${escapeHtml(loginMessage)}</p>` : "";
  el.innerHTML = `
    ${accounts}${listError}${hint}
    <div class="github-actions">
      <button id="login-github" class="ghost">+ Agregar cuenta de GitHub</button>
      <small class="muted">Antes de autorizar, entra en github.com con la cuenta que quieras agregar.</small>
    </div>
  `;
  document.querySelector<HTMLButtonElement>("#login-github")!.addEventListener("click", () => void startGitHubLogin());
  el.querySelectorAll<HTMLButtonElement>("[data-remove-account]").forEach((button) => {
    button.addEventListener("click", () => void removeGitHubAccount(button.dataset.removeAccount!));
  });
}

function renderCopilotAccount(item: AccountQuota): string {
  const remove = `<button class="ghost small" data-remove-account="${escapeHtml(item.username)}">Quitar</button>`;
  const q = item.quota;
  if (!q || q.quotas.length === 0) {
    return `
      <div class="copilot-account">
        <div class="kiro-head">
          <span class="kiro-name">GitHub Copilot <span class="muted">@${escapeHtml(item.username)}</span></span>
          ${remove}
        </div>
        <p class="muted">${escapeHtml(item.error ?? "Sin datos de Copilot.")}</p>
      </div>
    `;
  }
  const main =
    q.quotas.find((x) => x.name === "premium_interactions" && !x.unlimited) ??
    q.quotas.find((x) => !x.unlimited) ??
    q.quotas[0];
  const percent = main.percent_used;
  const tone = percent >= 90 ? "danger" : percent >= 70 ? "warn" : "ok";
  const reset = q.reset_date
    ? new Date(q.reset_date).toLocaleDateString("es-ES", { day: "2-digit", month: "2-digit", timeZone: "UTC" })
    : "—";
  const account = [`@${q.username ?? item.username}`, q.email].filter(Boolean).join(" · ");
  return `
    <div class="copilot-account">
      <div class="kiro-head">
        <span class="kiro-name">GitHub Copilot <span class="badge" title="${escapeHtml(`${q.plan} · ${q.sku ?? "sin SKU"}`)}">Copilot ${escapeHtml(copilotPlanLabel(q.plan, q.sku))}</span></span>
        <span class="muted">Reinicia el ${escapeHtml(reset)} ${remove}</span>
      </div>
      <div class="kiro-progress">
        <div class="bar quota-bar"><div class="fill ${tone}" style="width:${percent}%"></div></div>
        <strong class="kiro-percent ${tone}-text">${fmtPct(percent)}</strong>
      </div>
      <small class="muted">${fmtCredits(main.entitlement - main.remaining)} usados / ${fmtCredits(main.entitlement)} · ${escapeHtml(main.name)}</small>
      <p class="account-line">Cuenta: <strong>${escapeHtml(account)}</strong></p>
    </div>
  `;
}

async function removeGitHubAccount(username: string): Promise<void> {
  if (busy) return;
  if (!window.confirm(`¿Quitar la cuenta @${username}? Se borrará su token del almacén seguro.`)) return;
  try {
    await invoke("github_remove_account", { username });
    setStatus(`Cuenta @${username} quitada.`);
  } catch (error) {
    setStatus(`No se pudo quitar @${username}: ${String(error)}`);
  }
  await load();
}

async function startGitHubLogin(): Promise<void> {
  if (deviceLogin) return;
  loginMessage = "Solicitando código a GitHub…";
  renderCopilotQuota();
  try {
    deviceLogin = await invoke<DeviceLogin>("github_login_start");
    loginMessage = null;
  } catch (error) {
    loginMessage = String(error);
    renderCopilotQuota();
    return;
  }
  renderCopilotQuota();
  scheduleLoginPoll(deviceLogin.interval);
}

function scheduleLoginPoll(seconds: number): void {
  loginTimer = window.setTimeout(() => void pollLogin(), seconds * 1000);
}

async function pollLogin(): Promise<void> {
  if (!deviceLogin) return;
  try {
    const result = await invoke<LoginPoll>("github_login_poll", { deviceCode: deviceLogin.device_code });
    if (result.status === "ok") {
      deviceLogin = null;
      setStatus(`Sesión iniciada como @${result.username}`);
      await load();
      return;
    }
    if (result.status === "slow_down" && result.interval) deviceLogin.interval = result.interval;
    scheduleLoginPoll(deviceLogin.interval);
  } catch (error) {
    deviceLogin = null;
    loginMessage = String(error);
    renderCopilotQuota();
  }
}

function cancelLogin(): void {
  window.clearTimeout(loginTimer);
  deviceLogin = null;
  loginMessage = null;
  renderCopilotQuota();
}

function renderLimits(): void {
  const el = document.querySelector<HTMLDivElement>("#limits")!;
  if (!config) return;
  const models = config.catalog.filter((m) => m.free);
  const copilotInput = `
    <label class="limit-card accent">
      <span>GitHub Copilot Student</span>
      <input type="number" min="0" step="any" value="${config.copilot_monthly_credits}" data-copilot-limit />
      <small>créditos incluidos por mes · verifica el límite en tu cuenta de GitHub</small>
    </label>
  `;
  const poolInput = `
    <label class="limit-card accent">
      <span>Pool gratuito compartido (por IP)</span>
      <input type="number" min="0" step="10" value="${config.pool_daily_requests}" data-pool-limit />
      <small>solicitudes por día UTC</small>
    </label>
  `;
  const modelInputs = models
    .map((m) => {
      const current = config!.models[m.id]?.daily_requests ?? 0;
      return `
        <label class="limit-card">
          <span>${escapeHtml(m.name)}</span>
          <input type="number" min="0" step="10" value="${current}" data-model-limit="${escapeHtml(m.id)}" />
          <small>${escapeHtml(m.id)} · contexto ${fmt(m.context)}</small>
        </label>
      `;
    })
    .join("");
  el.innerHTML = `
    <section class="limit-group">
      <h3>Reinicio mensual</h3>
      <div class="limits-grid">${copilotInput}</div>
    </section>
    <section class="limit-group">
      <h3>Reinicio diario UTC</h3>
      <div class="limits-grid">${poolInput}${modelInputs}</div>
    </section>
  `;
}

function renderUsageChart(): void {
  const el = document.querySelector<HTMLDivElement>("#usage-chart")!;
  const range = document.querySelector<HTMLSpanElement>("#chart-range")!;

  range.textContent = period === "session"
    ? "La sesión no es un período de facturación de GitHub"
    : `Período: ${periodLabels[period]}${copilotUsage ? ` · ${copilotUsage.period_from} – ${copilotUsage.period_to}` : ""}`;

  const groups: string[] = [];
  const monthlyLimit = config?.copilot_monthly_credits ?? 0;
  if (copilotUsage) {
    const monthlyUsed = copilotUsage.monthly_models.reduce((sum, item) => sum + item.credits, 0);
    const monthlyRemaining = Math.max(0, monthlyLimit - monthlyUsed);
    const monthlyPercent = monthlyLimit > 0 ? Math.min(100, (monthlyUsed / monthlyLimit) * 100) : 0;
    const periodRows = copilotUsage.period_supported
      ? renderCreditRows(copilotUsage.period_models, monthlyLimit)
      : '<p class="muted">GitHub no ofrece consumo por sesión; selecciona día, semana o mes.</p>';
    const monthlyBalance = monthlyLimit <= 0
      ? '<p class="muted">Configura el límite mensual de créditos de tu plan en “Límites configurados” para calcular el saldo restante.</p>'
      : copilotUsage.monthly_models.length === 0
        ? '<p class="muted">GitHub no publicó registros de consumo para el ciclo; el saldo restante no se puede calcular con fiabilidad.</p>'
        : `<div class="quota-line"><span>Consumo del ciclo</span><strong>${fmtCredits(monthlyUsed)} / ${fmtCredits(monthlyLimit)} créditos · saldo calculado: ${fmtCredits(monthlyRemaining)}</strong></div>
           <div class="bar quota-bar"><div class="fill ${monthlyPercent >= 90 ? "danger" : monthlyPercent >= 70 ? "warn" : "ok"}" style="width:${monthlyPercent}%"></div></div>`;
    groups.push(`
      <section class="usage-group">
        <div class="usage-group-head"><div><h3>Reinicio mensual · GitHub Copilot Student</h3><small>Uso reportado por GitHub · ciclo ${escapeHtml(copilotUsage.cycle_from)} – ${escapeHtml(copilotUsage.cycle_to)}</small></div></div>
        ${monthlyBalance}
        <h4>Créditos por modelo en ${escapeHtml(periodLabels[period].toLowerCase())}</h4>
        ${periodRows}
        <small class="muted">El saldo de Copilot se reinicia mensualmente. La API puede tardar en publicar datos y quizá no exponga el uso de créditos incluidos de Copilot Student.</small>
      </section>
    `);
  } else {
    const message = copilotError
      ? `${githubConnected ? "No se pudo cargar el uso de Copilot" : "No se pudo consultar la conexión de GitHub"}: ${escapeHtml(copilotError)}`
      : "Conecta GitHub para consultar los créditos y el desglose por modelo. Si el token no permite leer facturación, GitHub devolverá un error.";
    groups.push(`
      <section class="usage-group">
        <div class="usage-group-head"><div><h3>Reinicio mensual · GitHub Copilot Student</h3><small>Cuota mensual; no hay límites diarios o semanales oficiales.</small></div></div>
        <p class="muted">${message}</p>
      </section>
    `);
  }

  if (overview) {
    const pool = overview.pool;
    const poolUsed = pool.usage.requests;
    const poolRemaining = Math.max(0, pool.limit_requests - poolUsed);
    const poolPercent = pool.limit_requests > 0 ? Math.min(100, (poolUsed / pool.limit_requests) * 100) : 0;
    groups.push(`
      <section class="usage-group">
        <div class="usage-group-head"><div><h3>Reinicio diario UTC · OpenCode</h3><small>Datos locales de la base OpenCode · el límite del pool es configurable/estimado</small></div></div>
        <div class="quota-line"><span>Pool gratuito de hoy</span><strong>${fmt(poolUsed)} / ${fmt(pool.limit_requests)} solicitudes · restan ${fmt(poolRemaining)}</strong></div>
        <div class="bar quota-bar"><div class="fill ${poolPercent >= 90 ? "danger" : poolPercent >= 70 ? "warn" : "ok"}" style="width:${poolPercent}%"></div></div>
        <h4>Solicitudes por modelo en ${escapeHtml(periodLabels[period].toLowerCase())}</h4>
        ${renderRequestRows(overview.models)}
      </section>
    `);
  } else {
    groups.push(`
      <section class="usage-group">
        <div class="usage-group-head"><div><h3>Reinicio diario UTC · OpenCode</h3></div></div>
        <p class="muted">No se pudo leer la base de datos de OpenCode.</p>
      </section>
    `);
  }
  el.innerHTML = groups.join("");
}

function renderCreditRows(models: ModelCreditUsage[], limit: number): string {
  if (models.length === 0) return '<p class="muted">GitHub no publicó registros de consumo para este período; esto no confirma que el uso haya sido cero.</p>';
  const max = Math.max(...models.map((model) => model.credits), 0);
  return models.map((model) => {
    const width = limit > 0 ? Math.min(100, model.credits / limit * 100) : (max > 0 ? model.credits / max * 100 : 0);
    return `
      <div class="usage-row">
        <span>${escapeHtml(model.model)}</span>
        <div class="bar"><div class="fill ok" style="width:${width}%"></div></div>
        <strong>${fmtCredits(model.credits)} créditos</strong>
      </div>
    `;
  }).join("");
}

function renderRequestRows(models: ModelUsage[]): string {
  if (models.length === 0) return '<p class="muted">Sin llamadas en este período.</p>';
  const max = Math.max(...models.map((model) => model.usage.requests), 0);
  return models.map((model) => {
    const width = max > 0 ? model.usage.requests / max * 100 : 0;
    return `
      <div class="usage-row">
        <span>${escapeHtml(model.name)}</span>
        <div class="bar"><div class="fill ok" style="width:${width}%"></div></div>
        <strong>${fmt(model.usage.requests)} solicitudes</strong>
      </div>
    `;
  }).join("");
}

function renderTable(): void {
  const el = document.querySelector<HTMLTableElement>("#usage")!;
  if (!overview) {
    el.innerHTML = '<tbody><tr><td class="muted">No se pudo leer la base de datos de OpenCode.</td></tr></tbody>';
    return;
  }
  const rows = overview.models
    .map((m) => {
      const width = Math.min(100, m.percent);
      const tone = m.percent >= 90 ? "danger" : m.percent >= 70 ? "warn" : "ok";
      return `
        <tr>
          <td><strong>${escapeHtml(m.name)}</strong><small>${escapeHtml(m.model_id)}</small></td>
          <td class="num">${fmt(m.usage.requests)}</td>
          <td class="num">${fmt(m.usage.input)}</td>
          <td class="num">${fmt(m.usage.output)}</td>
          <td class="num">${fmt(m.usage.cache_read)}</td>
          <td class="num">${fmt(m.usage.total)}</td>
          <td class="num">${fmt(m.limit_requests)}</td>
          <td class="num ${m.remaining_requests === 0 ? "danger-text" : ""}">${fmt(m.remaining_requests)}</td>
          <td class="bar-cell"><div class="bar"><div class="fill ${tone}" style="width:${width}%"></div></div><small>${fmtPct(m.percent)}</small></td>
        </tr>
      `;
    })
    .join("");
  el.innerHTML = `
    <thead><tr><th>Modelo</th><th>Solicitudes</th><th>Input</th><th>Output</th><th>Caché</th><th>Total tokens</th><th>Límite</th><th>Restante</th><th>Uso</th></tr></thead>
    <tbody>${rows || '<tr><td colspan="9" class="muted">Sin llamadas en este periodo.</td></tr>'}</tbody>
  `;
}

function setStatus(text: string): void {
  document.querySelector<HTMLSpanElement>("#status")!.textContent = text;
}

async function load(): Promise<void> {
  if (busy) return;
  busy = true;
  setStatus("Cargando…");
  try {
    config = await invoke<AppConfig>("load_config");
    try {
      kiroUsage = await invoke<KiroUsage>("get_kiro_usage");
      kiroError = null;
    } catch (error) {
      kiroUsage = null;
      kiroError = String(error);
    }
    renderKiro();
    renderLimits();
    try {
      overview = await invoke<Overview>("get_overview", { period });
      renderNotice();
      renderSummary();
      renderTable();
    } catch (error) {
      overview = null;
      document.querySelector<HTMLDivElement>("#notice")!.innerHTML = "";
      renderSummary();
      renderTable();
      setStatus(`OpenCode: ${String(error)}`);
    }
    try {
      githubConnected = await invoke<boolean>("github_is_connected");
    } catch (error) {
      githubConnected = false;
      copilotError = String(error);
    }
    copilotUsage = null;
    copilotQuotas = [];
    copilotQuotaError = null;
    if (githubConnected) {
      copilotError = null;
      try {
        copilotQuotas = await invoke<AccountQuota[]>("get_copilot_quotas");
      } catch (error) {
        copilotQuotaError = String(error);
      }
      try {
        copilotUsage = await invoke<CopilotUsage>("get_copilot_usage", { period });
      } catch (error) {
        copilotError = String(error);
      }
    }
    renderCopilotQuota();
    renderUsageChart();
    if (overview) setStatus(`OpenCode: ${overview.db_path}`);
    if (copilotError && githubConnected) setStatus(`GitHub Copilot: ${copilotError}`);
  } catch (error) {
    setStatus(`Error: ${String(error)}`);
  } finally {
    busy = false;
  }
}

async function saveLimits(): Promise<void> {
  if (!config || busy) return;
  const poolInput = document.querySelector<HTMLInputElement>("[data-pool-limit]")!;
  const copilotInput = document.querySelector<HTMLInputElement>("[data-copilot-limit]")!;
  const copilotLimit = Number(copilotInput.value);
  if (!Number.isFinite(copilotLimit) || copilotLimit < 0) {
    setStatus("El límite mensual de Copilot debe ser un número igual o mayor que cero.");
    return;
  }
  config.copilot_monthly_credits = copilotLimit;
  config.pool_daily_requests = Number(poolInput.value) || 0;
  document.querySelectorAll<HTMLInputElement>("[data-model-limit]").forEach((input) => {
    const id = input.dataset.modelLimit!;
    config!.models[id] = {
      daily_requests: Number(input.value) || 0,
      daily_tokens: config!.models[id]?.daily_tokens ?? 0,
      enabled: config!.models[id]?.enabled ?? true,
    };
  });
  busy = true;
  try {
    await invoke("save_config", { config });
    setStatus("Límites guardados");
  } catch (error) {
    setStatus(`Error al guardar: ${String(error)}`);
  } finally {
    busy = false;
    await load();
  }
}

async function refreshCatalog(): Promise<void> {
  if (busy) return;
  busy = true;
  setStatus("Consultando catálogo…");
  try {
    const count = await invoke<number>("refresh_catalog");
    setStatus(`Catálogo actualizado: ${count} modelos`);
  } catch (error) {
    setStatus(`Error al actualizar catálogo: ${String(error)}`);
  } finally {
    busy = false;
    await load();
  }
}

function bind(): void {
  document.querySelectorAll<HTMLButtonElement>("[data-period]").forEach((button) => {
    button.addEventListener("click", () => {
      period = button.dataset.period as Period;
      document.querySelectorAll("[data-period]").forEach((el) => el.classList.remove("active"));
      button.classList.add("active");
      void load();
    });
  });
  document.querySelector<HTMLButtonElement>("#save-limits")!.addEventListener("click", () => void saveLimits());
  document.querySelector<HTMLButtonElement>("#refresh-catalog")!.addEventListener("click", () => void refreshCatalog());
  document.querySelector<HTMLButtonElement>("#refresh-usage")!.addEventListener("click", () => void load());
}

app.innerHTML = shell();
bind();
void load();
