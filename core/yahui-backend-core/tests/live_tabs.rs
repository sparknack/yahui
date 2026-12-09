//! `tab.create` on a workspace made a moment before (a named workspace in
//! the home folder, then a named and an unnamed tab). Run with
//! `HC_BIN=/path/to/hc cargo test -p yahui-backend-core --test live_tabs -- --include-ignored`.

mod common;

use common::*;
use serde_json::json;

#[test]
#[ignore = "set HC_BIN to a herdr-core (hc) 0.1.21 binary to run"]
fn tab_create_on_a_fresh_workspace_in_home() {
    let core = Core::started();
    let gw = Gateway::new(&core);
    let (mut c, mut m) = connect(&gw);
    m.until(&mut c, "live runtime", |st| st.runtimes().any(|r| r.freshness == yahui_protocol::catalog::Freshness::Live));
    let home = core.home();

    // A named workspace in the home folder (writes the document).
    let r = run(&mut c, &m, "workspace.create", json!({"folder": home, "label": "w2"}));
    let ws = s(&r["workspace_id"]);
    ids_resolve(&mut m, &mut c, &r);
    m.until(&mut c, "the workspace", |st| st.workspace(&ws).is_some());
    assert_eq!(m.tabs_of(&ws).len(), 1);

    // A named tab: in the catalog.
    let r = run(&mut c, &m, "tab.create", json!({"workspace_id": ws, "label": "T2"}));
    let t2 = s(&r["tab_id"]);
    m.until(&mut c, "the named tab", |st| st.tab(&t2).is_some());

    // An unnamed tab (what the app sends): in the catalog too.
    let r = run(&mut c, &m, "tab.create", json!({"workspace_id": ws}));
    let t3 = s(&r["tab_id"]);
    m.until(&mut c, "the unnamed tab", |st| st.tab(&t3).is_some());
    assert_eq!(m.tabs_of(&ws).len(), 3, "{:?}", m.tabs_of(&ws));

    // An unnamed workspace, then an unnamed tab with a folder (⌘T passes the focused cwd).
    let r = run(&mut c, &m, "workspace.create", json!({"folder": home}));
    let wu = s(&r["workspace_id"]);
    ids_resolve(&mut m, &mut c, &r);
    m.until(&mut c, "the unnamed workspace", |st| st.workspace(&wu).is_some());
    let r = run(&mut c, &m, "tab.create", json!({"workspace_id": wu, "folder": home}));
    let t4 = s(&r["tab_id"]);
    m.until(&mut c, "a tab of the unnamed workspace", |st| st.tab(&t4).is_some());
    assert_eq!(m.tabs_of(&wu).len(), 2, "{:?}", m.tabs_of(&wu));
}
