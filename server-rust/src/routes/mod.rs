pub mod admin;
pub mod core;
pub mod product_view;
pub mod thumbs;

use axum::Router;
use core::SharedState;

pub fn build_router(state: SharedState) -> axum::Router {
    Router::new()
        .merge(core::core_router())
        .merge(admin::admin_router())
        .merge(product_view::product_view_router())
        .merge(thumbs::thumbs_router())
        .fallback(crate::proxy::proxy_to_next)
        .with_state(state)
}
