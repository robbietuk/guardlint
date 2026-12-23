//! The plugins that ship with guardlint.
//!
//! To add one, write a module with a type that implements [`Plugin`] and list it in [`all`].

mod local;

use guardlint_core::Plugin;

/// Every plugin, in the order their rules are listed.
pub fn all() -> Vec<Box<dyn Plugin>> {
    vec![Box::new(local::Local)]
}
