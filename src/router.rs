use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::http::{HeaderValue, header};
use axum::routing::{get, patch, post};
use tower::ServiceBuilder;
use tower_http::services::ServeDir;
use tower_http::set_header::SetResponseHeaderLayer;

use crate::handlers::{agent, audio, items, presentations, static_assets, surface_guard, ticketing};
use crate::state::AppState;

/// Static assets are public and versioned by the `?v=` query on the entry
/// points, so they may be stored. `must-revalidate` after the window keeps a
/// deploy from being invisible for longer than a minute.
pub const ASSET_CACHE_CONTROL: &str = "public, max-age=60, must-revalidate";

pub fn create_router(state: AppState) -> Router {
    let frontend_dir = state.frontend_dir.clone();
    // The panel bundle is ~1.2 MB across 85 modules reached through a six-level
    // import waterfall. `no-store` forbade both the browser and Cloudflare from
    // keeping any of it, so every visit re-downloaded all of it across the
    // tunnel, and the waterfall multiplied that by its depth. These files are
    // public and carry no secrets; a short freshness window is enough to make a
    // reload cheap while still picking up a deploy within a minute.
    let frontend_service = ServiceBuilder::new()
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static(ASSET_CACHE_CONTROL),
        ))
        .service(ServeDir::new(frontend_dir.clone()));

    Router::new()
        .route("/", get(static_assets::serve_index))
        .route("/panel", get(static_assets::serve_panel))
        .route("/panel/", get(static_assets::serve_panel))
        .nest_service("/assets", frontend_service)
        // The landing is self-contained: its stylesheet and images live under
        // /landing, so they need their own static service. Keeping it separate
        // means the panel bundle and the landing cannot interfere.
        .nest_service(
            "/landing",
            ServiceBuilder::new()
                .layer(SetResponseHeaderLayer::overriding(
                    header::CACHE_CONTROL,
                    HeaderValue::from_static(ASSET_CACHE_CONTROL),
                ))
                .service(ServeDir::new(frontend_dir.join("landing"))),
        )
        .route("/api/presentations", get(presentations::list::list))
        .route("/api/presentations", post(presentations::create::create))
        .route("/api/presentations/{id}", get(presentations::get::get))
        .route(
            "/api/presentations/{id}",
            patch(presentations::rename::rename),
        )
        .route(
            "/api/presentations/{id}",
            axum::routing::delete(presentations::delete::delete),
        )
        .route(
            "/api/presentations/{presentation_id}/items",
            post(items::add_text::add_text),
        )
        .route(
            "/api/presentations/{presentation_id}/tracks",
            post(items::upload_track::upload_track).layer(DefaultBodyLimit::max(101 * 1024 * 1024)),
        )
        .route(
            "/api/presentations/{presentation_id}/items/{item_id}/move",
            post(items::reorder::reorder),
        )
        .route(
            "/api/presentations/{presentation_id}/items/{item_id}",
            patch(items::update::update).delete(items::delete::delete),
        )
        .route(
            "/api/tracks/{id}/audio",
            get(audio::stream::stream).head(audio::stream::stream),
        )
        .route(
            "/api/agent/chat",
            post(agent::chat).layer(DefaultBodyLimit::max(101 * 1024 * 1024)),
        )
        // Async turns (S6/S7): same body as /api/agent/chat, answered 202 right
        // away; the turn keeps running server-side and is polled via the GET.
        .route(
            "/api/agent/chat/turns",
            post(agent::start_turn).layer(DefaultBodyLimit::max(101 * 1024 * 1024)),
        )
        .route("/api/agent/chat/turns/{turn_id}", get(agent::get_turn))
        .route("/api/agent/gpu-status", get(agent::gpu_status))
        .route("/api/agent/model", get(agent::get_model).patch(agent::set_model))
        .route("/api/agent/conversations", get(agent::list_conversations))
        .route(
            "/api/agent/conversations/{id}/messages",
            get(agent::get_conversation_messages),
        )
        .route(
            "/api/eventos",
            get(ticketing::events::list).post(ticketing::events::create),
        )
        .route(
            "/api/eventos/{id}",
            get(ticketing::events::get)
                .patch(ticketing::events::update)
                .delete(ticketing::events::delete),
        )
        .route(
            "/api/eventos/{id}/finalizar",
            post(ticketing::events::finalize),
        )
        .route("/api/eventos/{id}/reabrir", post(ticketing::events::reopen))
        .route(
            "/api/eventos/{id}/imagen",
            get(ticketing::events::get_poster)
                .post(ticketing::events::upload_poster)
                .layer(DefaultBodyLimit::max(11 * 1024 * 1024)),
        )
        .route(
            "/api/eventos/{id}/gastos",
            get(ticketing::expenses::list).post(ticketing::expenses::create),
        )
        .route(
            "/api/gastos/{id}",
            patch(ticketing::expenses::update).delete(ticketing::expenses::delete),
        )
        .route(
            "/api/eventos/{id}/resumen",
            get(ticketing::summary::get_summary),
        )
        .route(
            "/api/eventos/{id}/entradas",
            get(ticketing::tickets::list).post(ticketing::tickets::sell),
        )
        .route(
            "/api/entradas/{id}",
            get(ticketing::tickets::get)
                .patch(ticketing::tickets::update_contact)
                .delete(ticketing::tickets::delete),
        )
        .route(
            "/api/entradas/{id}/confirmar-pago",
            post(ticketing::tickets::confirm_payment),
        )
        .route("/api/entradas/checkin", post(ticketing::tickets::check_in))
        .route(
            "/api/public/ticket/{scan_token}",
            get(ticketing::tickets::get_public_ticket),
        )
        .route(
            "/api/eventos/{id}/interesados",
            get(ticketing::interests::list).post(ticketing::interests::create),
        )
        .route(
            "/api/interesados/{id}",
            get(ticketing::interests::get)
                .patch(ticketing::interests::update)
                .delete(ticketing::interests::delete),
        )
        .route(
            "/api/interesados/{id}/vender",
            post(ticketing::interests::convert),
        )
        // Applied last so it wraps every route above. `Router::layer` only
        // covers routes declared before it: placing it mid-chain left the
        // ticket and event routes unguarded, which the wiring test caught.
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            surface_guard::guard,
        ))
        .with_state(state)
}
