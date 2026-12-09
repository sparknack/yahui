//! Builders shared by the pure tests.
#![allow(dead_code)]

use hc_backend::terminals::{Record, Terminals};
use serde_json::{Value, json};

/// A terminal record as the core sends it.
pub fn term(address: &str) -> TermBuilder {
    TermBuilder(json!({
        "address": address, "argv": ["sh"], "cols": 80, "rows": 24, "created_ms": 1,
        "cwd": "/home/u", "labels": {}, "pid": 10, "screen": "exact", "state": "live"
    }))
}

pub struct TermBuilder(pub Value);

impl TermBuilder {
    pub fn label(mut self, k: &str, v: &str) -> Self {
        self.0["labels"][k] = v.into();
        self
    }
    pub fn space(self, s: &str) -> Self {
        self.label("herdr.space", s)
    }
    pub fn tab(self, t: &str) -> Self {
        self.label("herdr.tab", t)
    }
    pub fn parent(mut self, p: &str) -> Self {
        self.0["parent"] = p.into();
        self
    }
    pub fn cwd(mut self, c: &str) -> Self {
        self.0["cwd"] = c.into();
        self
    }
    pub fn foreground_cwd(mut self, c: &str) -> Self {
        self.0["foreground"] = json!({"pid": 11, "name": "vim", "argv": ["vim"], "cwd": c});
        self
    }
    pub fn finished(mut self, reason: &str) -> Self {
        self.0["state"] = "finished".into();
        self.0["reason"] = reason.into();
        self.0["exit_code"] = 0.into();
        self.0["pid"] = Value::Null;
        self
    }
    pub fn status(mut self, state: &str, kind: Option<&str>) -> Self {
        self.0["status"] = json!({"state": state, "kind": kind, "app": "claude", "msg": "m", "title": ""});
        self
    }
    pub fn set(mut self, k: &str, v: Value) -> Self {
        self.0[k] = v;
        self
    }
    pub fn build(self) -> Record {
        serde_json::from_value(self.0).unwrap()
    }
}

pub fn terminals(list: Vec<TermBuilder>) -> Terminals {
    list.into_iter().map(|b| b.build()).map(|t| (t.address.clone(), t)).collect()
}

pub fn pane(id: &str, terminal: &str) -> Value {
    json!({"id": id, "type": "block", "content": {"terminal": terminal}})
}

pub fn tab(id: &str, name: &str, children: Vec<Value>) -> Value {
    json!({"id": id, "name": name, "root": {"id": id, "type": "row", "children": children}})
}

pub fn space(id: &str, name: &str, folder: &str, tabs: Vec<Value>) -> Value {
    json!({"id": id, "name": name, "folder": folder, "tabs": tabs})
}

pub fn doc(spaces: Vec<Value>) -> Value {
    json!({ "spaces": spaces })
}
