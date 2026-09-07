// Log de erros local (M11, ver SPEC.md) — cada módulo chama isto nos seus
// `catch`, tanto pra erros do backend (chegam ao JS como rejeição do
// `invoke`) quanto pra erros só do frontend. Guardado em SQLite
// (`error_logs`, ver src-tauri/src/logs.rs) — nunca lança, é fire-and-forget
// (um erro a gravar o erro não pode derrubar o fluxo que já estava a lidar
// com o erro original).
export function logError(context, err) {
  const message = err instanceof Error ? err.message : String(err);
  window.__TAURI__.core.invoke("log_client_error", { context, message }).catch(() => {});
}
