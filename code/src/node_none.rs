//! In place of `node.rs` where that doesn't work yet: Windows. The usual helper runs there, the one that has what Node has doesn't.
use crate::host::In;
use rquickjs::{Ctx, Exception, Object};
use std::sync::mpsc::SyncSender;

#[derive(Clone, Default)]
pub struct Things;
impl Things { pub fn end(&self) {} }
pub fn set<'js>(cx: &Ctx<'js>, _: &Object<'js>, _: SyncSender<In>, _: Option<&[String]>, _: Things) -> rquickjs::Result<()> {
    Err(Exception::throw_message(cx, "This kind of extension doesn't run on Windows yet"))
}
