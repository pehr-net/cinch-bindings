//! The root of every bridge cinch-project builds for the `crates` and `pypi` routes. A
//! program's crates manifest names this file as its library (`[lib] path`), so the bridge
//! is that manifest's crates, cinch-route, and one import per foreign import declaration
//! cinch-project read from the program (`CINCH_ROUTE_IMPORTS`, see cinch-route-macros).
//! The same file serves every program; nothing here changes per program.

// Read so that rustc records the variable and cargo rebuilds the bridge when it changes.
const _: &str = env!("CINCH_ROUTE_IMPORTS");

// The route's own functions (`cinch_route::release` and the rest) are linked even when a
// program declares no import of its own.
extern crate cinch_route;

cinch_route_macros::imports!();
