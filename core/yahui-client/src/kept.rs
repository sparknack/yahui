//! What this device keeps between starts, so that a start shows what was on
//! screen last time (01.01 §6.5 "客户端持久缓存"): per paired hub its last
//! machine list, per machine its last catalog snapshot, per conversation its
//! watch's own snapshot cut to the items around the reading place, and the
//! place itself. Opened tool contents are not kept (they load on expansion).
//!
//! Display only: capabilities, input and the preconditions of every command
//! come from the live connection. Each kept part carries the `cache_epoch`
//! of the answer it came from; a live answer with another epoch replaces it
//! (a catalog's new epoch also drops its machine's conversations). Hubs no
//! longer paired, machines removed or no longer listed, and a revoked hub
//! leave with what they kept.
//!
//! One JSON file the app names ([`crate::client::ClientOptions::kept`]),
//! written atomically (a file beside it, then a rename). A file that does
//! not read, or of another version, is no cache: nothing is migrated.

use serde::{Deserialize, Serialize};
use std::path::Path;
use yahui_protocol::agent::{ConversationSnapshot, ItemId};
use yahui_protocol::catalog::CatalogSnapshot;
use yahui_protocol::hub::Machine;
use yahui_protocol::MachineId;

/// A conversation keeps at most this many items...
pub const CONVERSATION_ROWS: usize = 120;
/// ...and at most this many bytes (its snapshot and its place).
pub const CONVERSATION_BYTES: usize = 256 * 1024;
/// The store keeps at most this many conversations...
pub const CONVERSATIONS: usize = 48;
/// ...and at most this many bytes in all (catalogs included; a machine's
/// catalog is kept whole, so only conversations are evicted).
pub const STORE_BYTES: usize = 12 * 1024 * 1024;

const VERSION: u32 = 1;

/// A paired hub's last machine list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeptHub {
    pub gateway_id: String,
    /// The hub's `cache_epoch` (its hello) when the list was kept.
    pub cache_epoch: String,
    pub machines: Vec<Machine>,
}

/// A machine's last catalog snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeptCatalog {
    pub machine_id: MachineId,
    /// The `cache_epoch` of the `catalog.watch` the snapshot came from.
    pub cache_epoch: String,
    pub snapshot: CatalogSnapshot,
    /// Its size in the file (counted against [`STORE_BYTES`]).
    #[serde(skip)]
    bytes: usize,
}

/// A conversation as it was last shown: its watch's own snapshot cut to the
/// items around the reading place, and the place.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeptConversation {
    pub machine_id: MachineId,
    pub conversation_id: String,
    /// The `cache_epoch` of the `agent.watch` the snapshot came from.
    pub cache_epoch: String,
    /// Where the user was reading, in the app's form; `None`: not told.
    pub place: Option<String>,
    /// The item the place is in; `None`: the end. Trimming keeps the items
    /// nearest to it.
    pub anchor: Option<ItemId>,
    /// The snapshot, its items in timeline order.
    pub snapshot: ConversationSnapshot,
    /// Its size in the file (counted against the limits).
    #[serde(skip)]
    bytes: usize,
}

fn json_bytes<T: Serialize>(v: &T) -> usize {
    serde_json::to_vec(v).map(|b| b.len()).unwrap_or(0)
}

impl KeptConversation {
    /// `snapshot` (a watch's, cut to at most [`CONVERSATION_ROWS`] items
    /// around `anchor`), its work items as heads, trimmed to
    /// [`CONVERSATION_BYTES`] by the item farthest from the anchor first
    /// (the one before it on a tie); only the turns of the items kept stay.
    pub fn new(
        machine_id: MachineId,
        conversation_id: String,
        cache_epoch: String,
        place: Option<String>,
        anchor: Option<ItemId>,
        mut snapshot: ConversationSnapshot,
    ) -> KeptConversation {
        // Opened contents are not kept: they load when opened again.
        let items: Vec<_> = std::mem::take(&mut snapshot.items).iter().map(|i| i.to_head()).collect();
        let mut at = anchor
            .as_ref()
            .and_then(|a| items.iter().position(|i| &i.id == a))
            .unwrap_or(items.len().saturating_sub(1));
        let sizes: Vec<usize> = items.iter().map(json_bytes).collect();
        let (mut lo, mut hi) = (0, items.len());
        let mut bytes = place.as_ref().map_or(0, String::len) + json_bytes(&snapshot) + sizes.iter().sum::<usize>();
        while hi > lo && (hi - lo > CONVERSATION_ROWS || bytes > CONVERSATION_BYTES) {
            if at - lo >= hi - 1 - at && at > lo {
                bytes -= sizes[lo];
                lo += 1;
            } else if hi - 1 > at {
                hi -= 1;
                bytes -= sizes[hi];
            } else {
                // Only the anchor is left and it is over the limit.
                bytes -= sizes[lo];
                lo += 1;
                at = lo;
            }
        }
        snapshot.page.has_more |= lo > 0;
        snapshot.items = items.into_iter().skip(lo).take(hi - lo).collect();
        let turns: std::collections::BTreeSet<_> = snapshot.items.iter().filter_map(|i| i.turn_id.clone()).collect();
        snapshot.turns.retain(|t| turns.contains(&t.id));
        let bytes = place.as_ref().map_or(0, String::len) + json_bytes(&snapshot);
        KeptConversation { machine_id, conversation_id, cache_epoch, place, anchor, snapshot, bytes }
    }

    fn bytes(&self) -> usize {
        self.bytes
    }

    fn is(&self, machine: &MachineId, conversation: &str) -> bool {
        &self.machine_id == machine && self.conversation_id == conversation
    }
}

#[derive(Serialize, Deserialize)]
struct File {
    version: u32,
    hubs: Vec<KeptHub>,
    catalogs: Vec<KeptCatalog>,
    conversations: Vec<KeptConversation>,
}

/// Everything kept. Conversations are in the order they were last shown,
/// the most recent last.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KeptBook {
    hubs: Vec<KeptHub>,
    catalogs: Vec<KeptCatalog>,
    conversations: Vec<KeptConversation>,
}

fn snapshot_bytes(s: &CatalogSnapshot) -> usize {
    serde_json::to_vec(s).map(|b| b.len()).unwrap_or(0)
}

impl KeptBook {
    pub fn hubs(&self) -> &[KeptHub] {
        &self.hubs
    }

    pub fn hub(&self, gateway_id: &str) -> Option<&KeptHub> {
        self.hubs.iter().find(|h| h.gateway_id == gateway_id)
    }

    pub fn catalog(&self, machine: &MachineId) -> Option<&KeptCatalog> {
        self.catalogs.iter().find(|c| &c.machine_id == machine)
    }

    pub fn conversations(&self) -> &[KeptConversation] {
        &self.conversations
    }

    pub fn conversation(&self, machine: &MachineId, conversation: &str) -> Option<&KeptConversation> {
        self.conversations.iter().find(|c| c.is(machine, conversation))
    }

    /// Bytes counted against [`STORE_BYTES`].
    pub fn bytes(&self) -> usize {
        self.catalogs.iter().map(|c| c.bytes).sum::<usize>()
            + self.conversations.iter().map(KeptConversation::bytes).sum::<usize>()
    }

    fn listed(&self, machine: &MachineId) -> bool {
        self.hubs
            .iter()
            .any(|h| h.machines.iter().any(|m| &m.id == machine))
    }

    /// Catalogs and conversations of machines no kept hub lists go.
    fn prune(&mut self) {
        let hubs = &self.hubs;
        let listed = |m: &MachineId| hubs.iter().any(|h| h.machines.iter().any(|x| &x.id == m));
        self.catalogs.retain(|c| listed(&c.machine_id));
        self.conversations.retain(|c| listed(&c.machine_id));
    }

    /// Keeps only the hubs named (the ones still paired); what only the
    /// others listed goes. Returns whether anything went.
    pub fn retain_hubs(&mut self, gateway_ids: &[String]) -> bool {
        let before = self.clone();
        self.hubs.retain(|h| gateway_ids.contains(&h.gateway_id));
        self.prune();
        *self != before
    }

    /// Hub `gateway_id`'s current list. A machine that leaves every kept
    /// list leaves with its catalog and conversations. Returns whether
    /// anything changed.
    pub fn set_hub(&mut self, gateway_id: &str, cache_epoch: &str, machines: Vec<Machine>) -> bool {
        let hub = KeptHub {
            gateway_id: gateway_id.to_owned(),
            cache_epoch: cache_epoch.to_owned(),
            machines,
        };
        match self.hubs.iter_mut().find(|h| h.gateway_id == gateway_id) {
            Some(h) if *h == hub => return false,
            Some(h) => *h = hub,
            None => self.hubs.push(hub),
        }
        self.prune();
        true
    }

    /// Machine `machine`'s current catalog (only a machine a kept hub
    /// lists). Another epoch than the kept one drops its conversations: the
    /// source made its caches anew. Returns whether anything changed.
    pub fn set_catalog(&mut self, machine: &MachineId, cache_epoch: &str, snapshot: CatalogSnapshot) -> bool {
        if !self.listed(machine) {
            return false;
        }
        let bytes = snapshot_bytes(&snapshot);
        let new = KeptCatalog {
            machine_id: machine.clone(),
            cache_epoch: cache_epoch.to_owned(),
            snapshot,
            bytes,
        };
        match self.catalogs.iter_mut().find(|c| &c.machine_id == machine) {
            Some(c) if *c == new => return false,
            Some(c) => {
                if c.cache_epoch != new.cache_epoch {
                    self.conversations.retain(|x| &x.machine_id != machine);
                }
                *c = new;
            }
            None => self.catalogs.push(new),
        }
        self.evict();
        true
    }

    /// A conversation as it is shown now (only of a machine a kept hub
    /// lists): it becomes the most recently shown;
    /// the least recently shown go while the store is over its limits.
    /// Returns whether anything changed.
    pub fn put_conversation(&mut self, c: KeptConversation) -> bool {
        if !self.listed(&c.machine_id) {
            return false;
        }
        let i = self
            .conversations
            .iter()
            .position(|x| x.is(&c.machine_id, &c.conversation_id));
        if c.bytes() > CONVERSATION_BYTES {
            // Its place and header alone are over the limit: nothing of it
            // is kept.
            return i.map(|i| self.conversations.remove(i)).is_some();
        }
        if let Some(i) = i {
            if i + 1 == self.conversations.len() && self.conversations[i] == c {
                return false;
            }
            self.conversations.remove(i);
        }
        self.conversations.push(c);
        self.evict();
        true
    }

    /// The conversation's live watch answered with `cache_epoch`: what was
    /// kept of another epoch goes. Returns whether they did.
    pub fn conversation_epoch(&mut self, machine: &MachineId, conversation: &str, cache_epoch: &str) -> bool {
        let before = self.conversations.len();
        self.conversations
            .retain(|c| !c.is(machine, conversation) || c.cache_epoch == cache_epoch);
        self.conversations.len() != before
    }

    /// The least recently shown conversations go while the store is over
    /// [`CONVERSATIONS`] or [`STORE_BYTES`].
    fn evict(&mut self) {
        let mut bytes = self.bytes();
        while !self.conversations.is_empty()
            && (self.conversations.len() > CONVERSATIONS || bytes > STORE_BYTES)
        {
            bytes -= self.conversations.remove(0).bytes();
        }
    }

    /// The user removed `machine`: it leaves every kept list, with its
    /// catalog and conversations. Returns whether anything went.
    pub fn remove_machine(&mut self, machine: &MachineId) -> bool {
        let before = self.clone();
        for h in &mut self.hubs {
            h.machines.retain(|m| &m.id != machine);
        }
        self.prune();
        *self != before
    }

    /// The file's bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        let f = File {
            version: VERSION,
            hubs: self.hubs.clone(),
            catalogs: self.catalogs.clone(),
            conversations: self.conversations.clone(),
        };
        serde_json::to_vec(&f).expect("plain values serialize")
    }

    /// A book from a file's bytes: bytes that do not decode, or another
    /// version, give an empty book.
    pub fn from_bytes(bytes: &[u8]) -> KeptBook {
        let Ok(f) = serde_json::from_slice::<File>(bytes) else {
            return KeptBook::default();
        };
        if f.version != VERSION {
            return KeptBook::default();
        }
        let mut book = KeptBook {
            hubs: f.hubs,
            catalogs: f.catalogs,
            conversations: f.conversations,
        };
        for c in &mut book.catalogs {
            c.bytes = snapshot_bytes(&c.snapshot);
        }
        for c in &mut book.conversations {
            c.bytes = c.place.as_ref().map_or(0, String::len) + json_bytes(&c.snapshot);
        }
        book.prune();
        book
    }
}

/// The book kept in `path` (empty when the file is missing or unreadable).
pub fn load(path: &Path) -> KeptBook {
    std::fs::read(path)
        .map(|b| KeptBook::from_bytes(&b))
        .unwrap_or_default()
}

/// Writes `bytes` to `path` atomically (a file beside it, then a rename;
/// readable by the user only).
pub fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = std::path::PathBuf::from(tmp);
    {
        use std::io::Write;
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let mut f = o.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

/// Keeps only the hubs named in the file at `path` (an unpair while no
/// client runs: the last hub of a phone). A missing file stays missing.
pub fn retain_hubs(path: &Path, gateway_ids: &[String]) -> std::io::Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let mut book = load(path);
    book.retain_hubs(gateway_ids);
    write(path, &book.to_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn machine(id: &str) -> Machine {
        serde_json::from_value(json!({
            "id": id, "label": id, "connection": "online", "transport": "ssh",
            "enabled": true, "order": 0, "last_error": null, "protocols": {"catalog": 1}
        }))
        .expect("a machine")
    }

    /// A snapshot told apart by its home directory (`home` also sizes it).
    fn snapshot(m: &str, home: &str) -> CatalogSnapshot {
        serde_json::from_value(json!({"machine_id": m, "revision": "1", "home": home}))
            .expect("a snapshot")
    }

    fn mid(s: &str) -> MachineId {
        MachineId::from(s)
    }

    /// A conversation's snapshot of `items` items, item i (`i<i>`, in turn
    /// `t<i>`) holding `item_len` bytes of text.
    fn conversation_snapshot(items: usize, item_len: usize) -> ConversationSnapshot {
        let items: Vec<_> = (0..items)
            .map(|i| json!({"id": format!("i{i}"), "position": format!("{}", i + 1), "revision": "1", "turn_id": format!("t{i}"),
                "kind": "assistant_message", "blocks": [{"type": "text", "body": {"text": "x".repeat(item_len)}}]}))
            .collect();
        let turns: Vec<_> = (0..items.len()).map(|i| json!({"id": format!("t{i}"), "position": format!("{}", i + 1), "revision": "1", "state": "ended"})).collect();
        serde_json::from_value(json!({
            "conversation": {"id": "k", "machine_id": "m1", "agent": {"kind": "claude"}, "generation": "g1"},
            "revision": "1", "info": {}, "capabilities": {"available": ["prompt.submit"]},
            "turns": turns, "items": items, "page": {"has_more": false, "index_state": "ready"}
        }))
        .expect("a conversation snapshot")
    }

    fn conv(m: &str, c: &str, items: usize, item_len: usize) -> KeptConversation {
        KeptConversation::new(mid(m), c.to_owned(), "e1".into(), Some("p".into()), None, conversation_snapshot(items, item_len))
    }

    fn ids(c: &KeptConversation) -> Vec<String> {
        c.snapshot.items.iter().map(|i| i.id.to_string()).collect()
    }

    fn book(machines: &[&str]) -> KeptBook {
        let mut b = KeptBook::default();
        b.set_hub("gw-1", "h1", machines.iter().map(|m| machine(m)).collect());
        b
    }

    #[test]
    fn keeps_hubs_catalogs_and_conversations_through_the_file() {
        let mut b = book(&["m1", "m2"]);
        assert!(b.set_catalog(&mid("m1"), "c1", snapshot("m1", "w1")));
        assert!(b.put_conversation(conv("m1", "k1", 3, 4)));
        let back = KeptBook::from_bytes(&b.to_bytes());
        assert_eq!(back, b);
        assert_eq!(back.hub("gw-1").map(|h| h.machines.len()), Some(2));
        assert_eq!(back.catalog(&mid("m1")).map(|c| c.cache_epoch.as_str()), Some("c1"));
        assert_eq!(back.conversation(&mid("m1"), "k1").map(|c| c.snapshot.items.len()), Some(3));
        assert!(back.bytes() > 0);
    }

    #[test]
    fn nothing_is_kept_of_a_machine_no_hub_lists() {
        let mut b = book(&["m1"]);
        assert!(!b.set_catalog(&mid("m9"), "c1", snapshot("m9", "w1")));
        assert!(!b.put_conversation(conv("m9", "k1", 1, 1)));
        assert!(b.catalog(&mid("m9")).is_none());
    }

    #[test]
    fn a_conversation_keeps_the_items_nearest_its_place() {
        let mut b = book(&["m1"]);
        let c = KeptConversation::new(mid("m1"), "k1".into(), "e1".into(), Some("p".into()), Some("i150".into()), conversation_snapshot(200, 2));
        b.put_conversation(c);
        let kept = b.conversation(&mid("m1"), "k1").unwrap();
        let got = ids(kept);
        assert_eq!(got.len(), CONVERSATION_ROWS);
        // The item at the place stays, with items on both sides of it, and
        // only their turns; earlier items left out say so.
        let at = got.iter().position(|i| i == "i150").expect("the anchor stays");
        assert!(at > 0 && at < got.len() - 1);
        assert_eq!(kept.snapshot.turns.len(), CONVERSATION_ROWS);
        assert!(kept.snapshot.page.has_more);
        // Bytes: 10 items of 64 KiB do not fit in 256 KiB; the end stays.
        let big = conv("m1", "k2", 10, 64 * 1024);
        b.put_conversation(big);
        let kept = b.conversation(&mid("m1"), "k2").unwrap();
        assert!(kept.bytes() <= CONVERSATION_BYTES);
        assert_eq!(ids(kept), ["i7", "i8", "i9"]);
        // What the file gives back is sized the same.
        let back = KeptBook::from_bytes(&b.to_bytes());
        assert_eq!(back.bytes(), b.bytes());
    }

    #[test]
    fn the_least_recently_shown_conversation_goes_first() {
        let mut b = book(&["m1"]);
        for i in 0..CONVERSATIONS {
            b.put_conversation(conv("m1", &format!("k{i}"), 1, 1));
        }
        // Shown again: k0 is now the most recent.
        let mut again = conv("m1", "k0", 1, 1);
        again.place = Some("q".into());
        b.put_conversation(again);
        b.put_conversation(conv("m1", "new", 1, 1));
        assert_eq!(b.conversations().len(), CONVERSATIONS);
        assert!(b.conversation(&mid("m1"), "k1").is_none());
        assert!(b.conversation(&mid("m1"), "k0").is_some());
        assert_eq!(b.conversations().last().map(|c| c.conversation_id.as_str()), Some("new"));
    }

    #[test]
    fn the_store_stays_under_its_bytes() {
        let mut b = book(&["m1", "m2"]);
        // A catalog of 2 MiB is kept whole; 48 conversations of 250 KiB
        // (~11.7 MiB) fit the count limit, not the bytes beside it.
        b.set_catalog(&mid("m2"), "c1", snapshot("m2", &"x".repeat(2 << 20)));
        for i in 0..CONVERSATIONS {
            b.put_conversation(conv("m1", &format!("k{i}"), 1, 250 * 1024));
        }
        assert!(b.bytes() <= STORE_BYTES);
        assert!(b.catalog(&mid("m2")).is_some());
        assert!(b.conversations().len() < CONVERSATIONS);
        assert!(b.conversation(&mid("m1"), "k0").is_none());
        assert_eq!(b.conversations().last().map(|c| c.conversation_id.as_str()), Some("k47"));
        // A place alone over a conversation's limit is not kept.
        let odd = KeptConversation::new(mid("m1"), "odd".into(), "e1".into(), Some("p".repeat(CONVERSATION_BYTES + 1)), None, conversation_snapshot(1, 1));
        assert!(!b.put_conversation(odd));
        assert!(b.conversation(&mid("m1"), "odd").is_none());
    }

    #[test]
    fn a_new_epoch_drops_what_the_old_one_kept() {
        let mut b = book(&["m1", "m2"]);
        b.set_catalog(&mid("m1"), "c1", snapshot("m1", "w1"));
        b.put_conversation(conv("m1", "k1", 1, 1));
        b.put_conversation(conv("m2", "k2", 1, 1));
        // Same epoch: kept.
        assert!(!b.conversation_epoch(&mid("m1"), "k1", "e1"));
        // The catalog's epoch changed: the machine's conversations go.
        assert!(b.set_catalog(&mid("m1"), "c2", snapshot("m1", "w2")));
        assert!(b.conversation(&mid("m1"), "k1").is_none());
        assert!(b.conversation(&mid("m2"), "k2").is_some());
        // The conversation's own epoch changed.
        assert!(b.conversation_epoch(&mid("m2"), "k2", "e2"));
        assert!(b.conversation(&mid("m2"), "k2").is_none());
    }

    #[test]
    fn a_removed_machine_leaves_with_what_it_kept() {
        let mut b = book(&["m1", "m2"]);
        b.set_catalog(&mid("m1"), "c1", snapshot("m1", "w1"));
        b.put_conversation(conv("m1", "k1", 1, 1));
        assert!(b.remove_machine(&mid("m1")));
        assert!(b.catalog(&mid("m1")).is_none());
        assert!(b.conversation(&mid("m1"), "k1").is_none());
        assert_eq!(b.hub("gw-1").map(|h| h.machines.len()), Some(1));
        // A machine that left the hub's list goes the same way.
        b.set_catalog(&mid("m2"), "c1", snapshot("m2", "w1"));
        b.set_hub("gw-1", "h1", vec![]);
        assert!(b.catalog(&mid("m2")).is_none());
    }

    #[test]
    fn an_unpaired_hub_leaves_with_what_only_it_listed() {
        let mut b = book(&["m1", "m2"]);
        b.set_hub("gw-2", "h2", vec![machine("m2")]);
        b.set_catalog(&mid("m1"), "c1", snapshot("m1", "w1"));
        b.set_catalog(&mid("m2"), "c1", snapshot("m2", "w1"));
        assert!(b.retain_hubs(&["gw-2".to_owned()]));
        assert!(b.hub("gw-1").is_none());
        assert!(b.catalog(&mid("m1")).is_none());
        // m2 is still listed by gw-2.
        assert!(b.catalog(&mid("m2")).is_some());
        assert!(b.retain_hubs(&[]));
        assert_eq!(b, KeptBook::default());
    }

    #[test]
    fn an_unreadable_file_or_another_version_is_no_cache() {
        assert_eq!(KeptBook::from_bytes(b"not json"), KeptBook::default());
        let mut b = book(&["m1"]);
        b.set_catalog(&mid("m1"), "c1", snapshot("m1", "w1"));
        let mut v: serde_json::Value = serde_json::from_slice(&b.to_bytes()).unwrap();
        v["version"] = json!(VERSION + 1);
        assert_eq!(KeptBook::from_bytes(&serde_json::to_vec(&v).unwrap()), KeptBook::default());
    }

    #[test]
    fn the_file_is_written_whole_and_pruned_by_the_shell() {
        let dir = std::env::temp_dir().join(format!("yahui-kept-{}", std::process::id()));
        let path = dir.join("start-cache.json");
        let mut b = book(&["m1"]);
        b.set_catalog(&mid("m1"), "c1", snapshot("m1", "w1"));
        write(&path, &b.to_bytes()).unwrap();
        assert_eq!(load(&path), b);
        assert!(!dir.join("start-cache.json.tmp").exists());
        retain_hubs(&path, &[]).unwrap();
        assert_eq!(load(&path), KeptBook::default());
        // A missing file stays missing.
        let none = dir.join("missing.json");
        retain_hubs(&none, &[]).unwrap();
        assert!(!none.exists());
    }
}
