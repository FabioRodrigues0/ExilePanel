//! Lista de upgrades sugeridos — estados Idle/Loading/Empty/Err/Blocked/Ready.

use gpui::{div, prelude::*, px, IntoElement, SharedString};

use crate::components::{badge, spinner};
use crate::stat_card::{error_text, muted_hint};
use crate::theme::{Theme, FONT};
use crate::upgrade_card::{upgrade_card, UpgradeCardData};

/// Estado visual da lista (sem I/O — o ecrã decide o mapeamento).
#[derive(Clone)]
pub enum UpgradeListState {
    /// Ainda não houve pesquisa.
    NotSearched,
    Loading {
        /// Ex.: "3/8 tabs" ou aviso de stall.
        progress: SharedString,
        cards: Vec<UpgradeCardData>,
        total: usize,
    },
    Empty,
    Error(SharedString),
    /// Ex.: PoE2 / API fechada.
    Blocked(SharedString),
    Ready {
        cards: Vec<UpgradeCardData>,
        /// Total antes do `take(N)` (p/ badge).
        total: usize,
    },
}

/// Painel «Upgrades sugeridos»: título + corpo conforme estado.
/// O botão «Procurar» fica no chamador (precisa de `cx.listener`).
pub fn upgrade_list(
    theme: &Theme,
    title: impl Into<SharedString>,
    state: &UpgradeListState,
) -> impl IntoElement {
    let mut col = div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_color(theme.c_rare)
                .font_family(FONT)
                .text_size(px(13.0))
                .child(title.into()),
        );

    match state {
        UpgradeListState::NotSearched => {
            col = col.child(muted_hint(
                theme,
                crate::i18n::t("Waiting for the automatic stash scan…"),
            ));
        }
        UpgradeListState::Loading {
            progress,
            cards,
            total,
        } => {
            let label = crate::i18n::tf("Looking for upgrades… {}", &[&progress]);
            col = col.child(spinner(theme, Some(label.as_str())));
            if *total > 0 {
                col = col.child(badge(
                    theme,
                    crate::i18n::tf("{} found so far", &[&total]),
                    Some(theme.c_rare),
                ));
                for card in cards {
                    col = col.child(upgrade_card(theme, card));
                }
            }
        }
        UpgradeListState::Empty => {
            col = col.child(muted_hint(
                theme,
                crate::i18n::t("No upgrade found in the last search."),
            ));
        }
        UpgradeListState::Error(e) => {
            col = col.child(error_text(theme, e.clone()));
        }
        UpgradeListState::Blocked(msg) => {
            col = col.child(muted_hint(theme, msg.clone()));
        }
        UpgradeListState::Ready { cards, total } => {
            col = col.child(badge(
                theme,
                format!("{total} upgrades"),
                Some(theme.c_rare),
            ));
            for card in cards {
                col = col.child(upgrade_card(theme, card));
            }
        }
    }

    col
}
