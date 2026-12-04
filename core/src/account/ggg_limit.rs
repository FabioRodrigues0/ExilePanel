//! Limitador partilhado por processo para a API de stash da GGG (lista e
//! detalhe), usado pelo Stashes, pelo valor da conta e pelo scan dos upgrades.
//!
//! A GGG manda em cada resposta:
//!   X-Rate-Limit-Policy: stash-request-limit
//!   X-Rate-Limit-Rules: Account
//!   X-Rate-Limit-Account: 15:10:60,30:300:300        (máx:janela s:castigo s)
//!   X-Rate-Limit-Account-State: 1:10:0,1:300:0       (hits:janela s:restrito s)
//! Antes de cada pedido calcula-se quanto esperar para nunca passar de uma
//! margem abaixo do máximo de cada regra (janela deslizante com os nossos
//! pedidos + os hits que o servidor diz ter visto). No 429 espera-se o
//! `Retry-After` e tenta-se de novo, em vez de falhar o ecrã.
//!
//! Os pedidos à stash saem um de cada vez (mutex assíncrono), para os
//! cabeçalhos de uma resposta contarem antes do pedido seguinte.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use tokio::time::Instant;

/// Tentativas depois de um 429 antes de desistir do pedido.
pub const MAX_429_RETRIES: usize = 3;
/// Sem `Retry-After` num 429: esperar isto.
pub const DEFAULT_RETRY_AFTER: Duration = Duration::from_secs(60);
/// Marca nos erros de limite (para quem chama reconhecer sem depender da língua).
pub const RATE_LIMIT_ERR: &str = "GGG rate limit";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limit {
    pub max: u32,
    pub period: Duration,
    pub penalty: Duration,
}

impl Limit {
    /// Máximo que nos permitimos: uma margem abaixo do teto da GGG
    /// (15 → 12, 30 → 25), nunca menos de 1.
    pub fn safe_max(&self) -> usize {
        let m = self.max as usize;
        if m <= 2 {
            return 1;
        }
        let margin = (m * 15).div_ceil(100).max(1);
        m - margin
    }
}

#[derive(Debug, Default)]
struct LimitTrack {
    limit: Option<Limit>,
    /// Pedidos contados nesta janela (nossos + os que o servidor viu a mais).
    hits: VecDeque<Instant>,
}

impl LimitTrack {
    fn prune(&mut self, now: Instant) {
        let Some(l) = self.limit else { return };
        while self.hits.front().is_some_and(|t| now.saturating_duration_since(*t) >= l.period) {
            self.hits.pop_front();
        }
    }
}

/// Lê "a:b:c,a:b:c" → [(a, b, c)].
fn parse_triples(v: &str) -> Vec<(u64, u64, u64)> {
    v.split(',')
        .filter_map(|part| {
            let mut it = part.trim().split(':').map(|x| x.trim().parse::<u64>().ok());
            Some((it.next()??, it.next()??, it.next()??))
        })
        .collect()
}

/// Estado puro (sem rede nem relógio próprio): testável com instantes falsos.
#[derive(Debug, Default)]
pub struct LimitState {
    /// "política|regra|janela" → contagem.
    tracks: HashMap<String, LimitTrack>,
    blocked_until: Option<Instant>,
}

impl LimitState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Conta um pedido que vai sair agora em todas as regras conhecidas.
    pub fn record_request(&mut self, now: Instant) {
        for t in self.tracks.values_mut() {
            t.prune(now);
            t.hits.push_back(now);
        }
    }

    /// Lê os cabeçalhos `X-Rate-Limit-*` de uma resposta (nomes sem
    /// distinção de maiúsculas).
    pub fn observe(&mut self, headers: &[(String, String)], now: Instant) {
        let get = |name: &str| -> Option<&str> {
            headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str())
        };
        let policy = get("X-Rate-Limit-Policy").unwrap_or("default").trim().to_string();
        let Some(rules) = get("X-Rate-Limit-Rules") else { return };
        for rule in rules.split(',').map(str::trim).filter(|r| !r.is_empty()) {
            let limits = get(&format!("X-Rate-Limit-{rule}")).map(parse_triples).unwrap_or_default();
            let states = get(&format!("X-Rate-Limit-{rule}-State")).map(parse_triples).unwrap_or_default();
            for (max, period, penalty) in limits {
                if period == 0 {
                    continue;
                }
                let key = format!("{policy}|{rule}|{period}");
                let track = self.tracks.entry(key).or_default();
                let fresh = track.limit.is_none();
                track.limit = Some(Limit {
                    max: max as u32,
                    period: Duration::from_secs(period),
                    penalty: Duration::from_secs(penalty),
                });
                track.prune(now);
                // A regra é nova: o pedido que acabou de sair ainda não contou.
                if fresh {
                    track.hits.push_back(now);
                }
                let Some(&(hits, _, restricted)) = states.iter().find(|(_, p, _)| *p == period) else {
                    continue;
                };
                // O servidor viu mais do que nós (outro cliente, outra sessão):
                // conta a diferença como pedidos de agora (lado seguro).
                let ours = track.hits.len() as u64;
                for _ in ours..hits {
                    track.hits.push_back(now);
                }
                if restricted > 0 {
                    self.block_for(now, Duration::from_secs(restricted));
                }
            }
        }
    }

    /// Nada sai antes de `now + d` (429 / regra em castigo).
    pub fn block_for(&mut self, now: Instant, d: Duration) {
        let until = now + d;
        self.blocked_until = Some(self.blocked_until.map_or(until, |b| b.max(until)));
    }

    /// Quanto esperar antes do próximo pedido (zero = pode sair já).
    pub fn wait_needed(&mut self, now: Instant) -> Duration {
        let mut wait = self
            .blocked_until
            .map(|b| b.saturating_duration_since(now))
            .unwrap_or_default();
        for t in self.tracks.values_mut() {
            t.prune(now);
            let Some(l) = t.limit else { continue };
            let safe = l.safe_max();
            if t.hits.len() >= safe {
                // O pedido mais antigo que tem de sair da janela para ficarmos
                // abaixo de `safe`.
                let oldest = t.hits[t.hits.len() - safe];
                let free_at = oldest + l.period;
                wait = wait.max(free_at.saturating_duration_since(now));
            }
        }
        wait
    }
}

/// Resposta crua (para o limitador não depender do reqwest nos testes).
#[derive(Debug, Clone)]
pub struct RawResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl RawResponse {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

pub fn parse_retry_after(v: Option<&str>) -> Duration {
    v.and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|s| s.is_finite() && *s >= 0.0)
        .map(|s| Duration::from_secs_f64(s.ceil()))
        .unwrap_or(DEFAULT_RETRY_AFTER)
}

pub struct GggLimiter {
    state: Mutex<LimitState>,
    serial: tokio::sync::Mutex<()>,
    waiting_until: Mutex<Option<Instant>>,
}

impl Default for GggLimiter {
    fn default() -> Self {
        Self::new()
    }
}

impl GggLimiter {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(LimitState::new()),
            serial: tokio::sync::Mutex::new(()),
            waiting_until: Mutex::new(None),
        }
    }

    /// Se há um pedido à espera do limite agora, quanto falta.
    pub fn waiting(&self) -> Option<Duration> {
        let until = (*self.waiting_until.lock().ok()?)?;
        let left = until.saturating_duration_since(Instant::now());
        (!left.is_zero()).then_some(left)
    }

    fn set_waiting(&self, until: Option<Instant>) {
        if let Ok(mut g) = self.waiting_until.lock() {
            *g = until;
        }
    }

    async fn wait_turn(&self) {
        loop {
            let wait = match self.state.lock() {
                Ok(mut s) => s.wait_needed(Instant::now()),
                Err(_) => Duration::ZERO,
            };
            if wait.is_zero() {
                self.set_waiting(None);
                return;
            }
            self.set_waiting(Some(Instant::now() + wait));
            tokio::time::sleep(wait).await;
        }
    }

    /// Corre um pedido respeitando o limite. `send` faz o pedido HTTP (é
    /// chamado de novo depois de cada 429). Devolve a resposta que não foi
    /// 429; depois de `MAX_429_RETRIES` 429 seguidos, erro com
    /// `RATE_LIMIT_ERR`.
    pub async fn run<F, Fut>(&self, mut send: F) -> Result<RawResponse, String>
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<RawResponse, String>>,
    {
        let _turn = self.serial.lock().await;
        let mut retries = 0usize;
        loop {
            self.wait_turn().await;
            if let Ok(mut s) = self.state.lock() {
                s.record_request(Instant::now());
            }
            let resp = send().await?;
            let now = Instant::now();
            if let Ok(mut s) = self.state.lock() {
                s.observe(&resp.headers, now);
            }
            if resp.status != 429 {
                return Ok(resp);
            }
            let retry_after = parse_retry_after(resp.header("Retry-After"));
            if let Ok(mut s) = self.state.lock() {
                s.block_for(now, retry_after);
            }
            retries += 1;
            eprintln!(
                "[stash] 429 da GGG, a esperar {}s (tentativa {retries}/{MAX_429_RETRIES})",
                retry_after.as_secs()
            );
            if retries > MAX_429_RETRIES {
                return Err(format!(
                    "{RATE_LIMIT_ERR} reached, try again in {}s",
                    retry_after.as_secs()
                ));
            }
        }
    }
}

/// O limitador único do processo para a API de stash.
pub fn stash_limiter() -> &'static GggLimiter {
    static L: OnceLock<GggLimiter> = OnceLock::new();
    L.get_or_init(GggLimiter::new)
}

/// Para a UI: segundos que faltam se um pedido à stash está à espera do limite.
pub fn stash_wait_secs() -> Option<u64> {
    stash_limiter().waiting().map(|d| d.as_secs().max(1))
}

pub fn is_rate_limit_error(e: &str) -> bool {
    e.contains(RATE_LIMIT_ERR)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    fn h(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn ggg_headers(state: &str) -> Vec<(String, String)> {
        h(&[
            ("x-rate-limit-policy", "stash-request-limit"),
            ("x-rate-limit-rules", "Account"),
            ("x-rate-limit-account", "15:10:60,30:300:300"),
            ("x-rate-limit-account-state", state),
        ])
    }

    #[test]
    fn safe_max_leaves_margin() {
        let l = |max| Limit { max, period: Duration::from_secs(10), penalty: Duration::ZERO };
        assert_eq!(l(15).safe_max(), 12);
        assert_eq!(l(30).safe_max(), 25);
        assert_eq!(l(1).safe_max(), 1);
        assert_eq!(l(5).safe_max(), 4);
    }

    #[test]
    fn no_headers_no_wait() {
        let mut s = LimitState::new();
        let t0 = Instant::now();
        for _ in 0..50 {
            s.record_request(t0);
        }
        assert_eq!(s.wait_needed(t0), Duration::ZERO);
    }

    #[test]
    fn reads_headers_and_waits_before_the_limit() {
        let mut s = LimitState::new();
        let t0 = Instant::now();
        // 1º pedido: regras ainda desconhecidas.
        s.record_request(t0);
        s.observe(&ggg_headers("1:10:0,1:300:0"), t0);
        assert_eq!(s.wait_needed(t0), Duration::ZERO);
        // Mais 10 → 11 na janela de 10 s: ainda abaixo de 12.
        for _ in 0..10 {
            s.record_request(t0);
        }
        assert_eq!(s.wait_needed(t0), Duration::ZERO);
        s.record_request(t0);
        // 12 = margem da regra 15:10 → esperar até o 1º sair da janela.
        assert_eq!(s.wait_needed(t0), Duration::from_secs(10));
        // Passada a janela de 10 s, a de 300 s (25) ainda deixa sair.
        let t1 = t0 + Duration::from_secs(10);
        assert_eq!(s.wait_needed(t1), Duration::ZERO);
    }

    #[test]
    fn long_window_paces_requests() {
        let mut s = LimitState::new();
        let t0 = Instant::now();
        s.record_request(t0);
        s.observe(&ggg_headers("1:10:0,1:300:0"), t0);
        // 25 pedidos espaçados 1 s → a janela de 300 s fica cheia.
        let mut t = t0;
        for _ in 0..24 {
            t += Duration::from_secs(1);
            s.record_request(t);
        }
        let w = s.wait_needed(t);
        // Tem de esperar até o pedido de t0 sair da janela de 300 s.
        assert_eq!(w, (t0 + Duration::from_secs(300)) - t);
    }

    #[test]
    fn server_state_counts_hits_we_did_not_see() {
        let mut s = LimitState::new();
        let t0 = Instant::now();
        s.record_request(t0);
        // O servidor já viu 12 hits na janela de 10 s (outro cliente).
        s.observe(&ggg_headers("12:10:0,12:300:0"), t0);
        assert_eq!(s.wait_needed(t0), Duration::from_secs(10));
    }

    #[test]
    fn restricted_state_blocks() {
        let mut s = LimitState::new();
        let t0 = Instant::now();
        s.record_request(t0);
        s.observe(&ggg_headers("16:10:60,16:300:0"), t0);
        assert!(s.wait_needed(t0) >= Duration::from_secs(60));
    }

    fn resp(status: u16, headers: Vec<(String, String)>) -> RawResponse {
        RawResponse { status, headers, body: "{}".into() }
    }

    #[tokio::test(start_paused = true)]
    async fn waits_from_headers_between_requests() {
        let lim = GggLimiter::new();
        let calls = Arc::new(AtomicUsize::new(0));
        let start = Instant::now();
        // Servidor diz que já houve 12 hits em 10 s: o 1º sai já, o 2º espera.
        for i in 0..2 {
            let c = calls.clone();
            let r = lim
                .run(|| {
                    let c = c.clone();
                    async move {
                        c.fetch_add(1, Ordering::SeqCst);
                        Ok(resp(200, ggg_headers("12:10:0,12:300:0")))
                    }
                })
                .await;
            assert!(r.is_ok());
            if i == 0 {
                assert_eq!(Instant::now(), start);
            }
        }
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert!(Instant::now() - start >= Duration::from_secs(10));
    }

    #[tokio::test(start_paused = true)]
    async fn resumes_after_429() {
        let lim = GggLimiter::new();
        let calls = Arc::new(AtomicUsize::new(0));
        let start = Instant::now();
        let c = calls.clone();
        let r = lim
            .run(|| {
                let c = c.clone();
                async move {
                    if c.fetch_add(1, Ordering::SeqCst) == 0 {
                        Ok(resp(429, h(&[("Retry-After", "7")])))
                    } else {
                        Ok(resp(200, vec![]))
                    }
                }
            })
            .await
            .unwrap();
        assert_eq!(r.status, 200);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert!(Instant::now() - start >= Duration::from_secs(7));
    }

    #[tokio::test(start_paused = true)]
    async fn gives_up_after_repeated_429() {
        let lim = GggLimiter::new();
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        let r = lim
            .run(|| {
                let c = c.clone();
                async move {
                    c.fetch_add(1, Ordering::SeqCst);
                    Ok(resp(429, h(&[("Retry-After", "1")])))
                }
            })
            .await;
        let e = r.unwrap_err();
        assert!(is_rate_limit_error(&e));
        assert_eq!(calls.load(Ordering::SeqCst), MAX_429_RETRIES + 1);
    }
}
