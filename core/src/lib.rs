// Standard library prelude re-exports to prevent shadowing issues with ::core::...
pub use std::{
    any, array, cell, clone, cmp, convert, default, error, fmt, future, hash, hint, iter,
    marker, mem, num, ops, option, panic, pin, ptr, result, slice, str, sync, task, time,
};

// Re-exportado p/ os consumidores (app-gpui) nomearem o MESMO tipo Connection
// que o core usa, sem adicionar rusqlite como dep direta (evita divergir versão).
pub use rusqlite;

pub mod account;
pub mod build_edit;
pub mod build_view;
pub mod calc;
pub mod cluster_jewels;
pub mod db;
pub mod gem_edit;
pub mod gamedata;
pub mod game_text;
pub mod item_edit;
pub mod leagues;
pub mod logs;
pub mod passive_path;
pub mod pob;
pub mod radius_transform;
pub mod tree_scan;
pub mod price_check;
pub mod select_preview;
pub mod settings;
pub mod timeless;
pub mod tree_id_map;
pub mod tree_jewels;
