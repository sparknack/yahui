# Yahui non-UI additions (`yahui/1`)

> **Partly historical.** Written for the Go gateway (since removed). Still served by the Rust hub and source: `command.submit`, `prompt.submit`, `agent.interrupt`, `worktree.list`. Not in the Rust protocol: `conversation.children`, `gateway.connection_info`, `preconditions.*`, and Bonjour discovery (`_yahui._tcp`). The current types are in `core/yahui-protocol/src/`.

Existing framing/watch/terminal contract remains unchanged. All collection responses use arrays, decimal-string revisions and opaque cursors. Limits default 60, maximum 200. Business errors retain `error.data {code,message,retry}`. This file fixes the Gateway wire; internal adapters may use their own types.

| Method | Params | Result |
|---|---|---|
| device.list | {} | {devices:[{id,name,permission,owner,revoked}]} (owner only) |
| device.revoke | {device_id} | {device_id,revoked:true} (owner only) |
| relay.credentials | {} | RelayCredential or null when disabled; current authenticated device only |
| device.push.register | {token} | {registered:true} (current device only) |
| device.push.unregister | {} | {registered:false} |
| command.resolve | {command_id,device_id?,expected_state:"outcome_unknown",acknowledge_unknown:true} | original Command with resolution:{acknowledged_by,acknowledged_at}; original outcome_unknown state is unchanged |
| conversation.list | {runtime_id?,workspace_id?,provider?,cursor?,limit?} | {cache_epoch,conversations:Conversation[],next_cursor:null|string,index_state:"ready"|"building"} |
| conversation.search | {runtime_id?,workspace_id?,provider?,query,cursor?,limit?} | {cache_epoch,matches:[{conversation_id,item_id,position,excerpt}],next_cursor:null|string,index_state:"ready"|"building"} |
| attachment.begin | {pane_id,purpose:"prompt",name,mime,size,sha256} | {upload_id,max_chunk_bytes,expires_at} |
| attachment.write | {upload_id,offset,data_base64} | {upload_id,next_offset} |
| attachment.finish | {upload_id} | {attachment_id,name,mime,size,sha256,expires_at} |
| attachment.abort | {upload_id} | {aborted:true} |

Attachment IDs are bound to the authenticated device and the observed target binding. `prompt.submit` accepts `input:{text,attachment_ids?:[]}`; only adapter-confirmed provider input syntax is allowed. No client native path is accepted. Upload maximum/chunk sizes and expiration are returned by the service. Downloads continue through `blob.read {blob_id,offset,max_bytes}`. `conversation.children` remains `{children:[{conversation_id,availability,read_only:true}]}`.

Workspace, tab, worktree and agent-start operations use `command.submit` as defined in [workspace management](workspace-management.md), including the read-only `worktree.list` RPC and public result handles. All writes require `preconditions.runtime_epoch`; existing-object operations also require `preconditions.revision`, and close/remove require `input.confirm:true`. Creates and worktree open always preserve focus. `agent.interrupt` retains the existing full pane binding preconditions, accepts empty input and is permitted only while working; blocked and idle states refuse it.

Command returns its original `{id,kind,state,created_at,dispatch_deadline,updated_at,target,result,error}` plus optional `resolution`. Resolve requires control; the initiating device may resolve its own command and an owner may name another device. It never replays or converts an unknown result into success. Cache clearing is local-admin/CLI only and changes cache epoch while retaining identities, devices and journal. Old watches/connections resnapshot; old target/token references cannot submit new work.

`gateway.connection_info` remains structured endpoints with live `endpoints_revision` and configured `relay_enabled`; `gateway.endpoints_changed {endpoints_revision}` tells clients to refetch. RelayCredential is `{url:BASE_WS_OR_WSS_ORIGIN,gateway_id,credential,expires_at:RFC3339,kind:"pair"|"device"}`. Pairing/invitation carries the same object, or null/omitted when disabled. Bonjour `_yahui._tcp` advertises only protocol, gateway ID and endpoint port; discovery never grants trust.

Terminal open/bind/events retain architecture fields and the existing examples. Tickets are single use, device+route+endpoint bound, with a 30-second lifetime. Observe cannot write; Claude/Codex/Pi cannot open either terminal mode. Unconfirmed cleanup holds cleaning.
