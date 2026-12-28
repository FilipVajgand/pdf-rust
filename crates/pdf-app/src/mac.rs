//! Dock > Quit and logging out end the app without asking GPUI, which would lose unsaved changes.
//! This has macOS ask the app first.

use futures::{StreamExt, channel::mpsc};
use gpui::{App, EntityId};
use objc2::{
    ffi::class_addMethod,
    runtime::{AnyClass, AnyObject, Imp, Sel},
    sel,
};
use std::{
    collections::HashSet,
    sync::{LazyLock, Mutex, OnceLock},
};

/// The documents that would lose something.
static UNSAVED: LazyLock<Mutex<HashSet<EntityId>>> = LazyLock::new(Default::default);
static ASK: OnceLock<mpsc::UnboundedSender<()>> = OnceLock::new();

pub fn set_unsaved(document: EntityId, unsaved: bool) {
    let mut all = UNSAVED.lock().unwrap();
    if unsaved {
        all.insert(document)
    } else {
        all.remove(&document)
    };
}

/// Whether nothing would be lost if the app ended now.
pub fn may_end() -> bool {
    UNSAVED.lock().unwrap().is_empty()
}

/// Lets the app end, now that everyone was asked.
pub fn forget_unsaved() {
    UNSAVED.lock().unwrap().clear();
}

/// Calls `quit` when macOS wants the app to end while there are unsaved changes.
pub fn before_quitting(quit: impl Fn(&mut App) + 'static, cx: &mut App) {
    let (ask, mut asked) = mpsc::unbounded();
    let Some(class) = AnyClass::get(c"GPUIApplicationDelegate") else { return };
    if ASK.set(ask).is_err() {
        return;
    }
    cx.spawn(async move |cx| {
        while asked.next().await.is_some() {
            cx.update(|cx| quit(cx));
        }
    })
    .detach();
    // SAFETY: the function has the signature that AppKit documents for this method, which is what
    // the type string says: an unsigned integer from self, the selector and the application.
    unsafe {
        let method: extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> usize = should_terminate;
        let method =
            std::mem::transmute::<extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> usize, Imp>(method);
        class_addMethod((&raw const *class).cast_mut(), sel!(applicationShouldTerminate:), method, c"Q@:@".as_ptr());
    }
}

extern "C-unwind" fn should_terminate(_: *mut AnyObject, _: Sel, _: *mut AnyObject) -> usize {
    const CANCEL: usize = 0;
    const NOW: usize = 1;
    if may_end() {
        return NOW;
    }
    if let Some(ask) = ASK.get() {
        let _ = ask.unbounded_send(());
    }
    CANCEL
}
