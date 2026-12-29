use super::*;

/// A creative mode tab a mod declares, as [`Registrar::declare_creative_tab`](CreativeTabsRegistrar::declare_creative_tab)
/// takes it.
///
/// Fields are owned strings, matching the stored [`CreativeTabDeclaration`].
/// Neighbouring declaration inputs (`declare_attribute`) take `&str`; this
/// struct is the issue call site's shape, so literals convert with `.into()`.
#[derive(Clone, Debug)]
pub struct CreativeTab {
    /// The tab's id: a bare `path` uses this mod's namespace (`cedar_works` of
    /// `example` is `example:cedar_works`); an explicit valid `namespace:path`
    /// keeps its namespace.
    pub id: String,
    /// The tab's title text, used as the fallback of `itemGroup.<mod id>.<name>`.
    pub title: String,
    /// The item id drawn as the tab's icon (`example:cedar_log`).
    pub icon: String,
    /// Where the tab sits relative to an existing tab.
    pub order: TabOrder,
}

/// Where a declared creative tab sits relative to an anchor tab id.
///
/// Ordering is relative, never an absolute index. Two tabs anchored after the
/// same tab keep declaration order on both sides.
#[derive(Clone, Debug, PartialEq, Eq, sunrise_mod_api_macros::Wire)]
pub enum TabOrder {
    /// Insert immediately before the named tab.
    Before(String),
    /// Insert immediately after the named tab.
    After(String),
}

/// A creative mode tab a mod declared, as the game reads it when it grows the
/// creative catalog.
#[derive(Clone, Debug, PartialEq, Eq)]
// exhaustive: only registration builds it; the game reads it
#[derive(sunrise_mod_api_macros::Wire)]
pub struct CreativeTabDeclaration {
    /// The declaring mod's id, which a refusal names.
    pub mod_id: String,
    /// The tab's namespaced id (`example:cedar_works`).
    pub id: String,
    /// The tab's title text.
    pub title: String,
    /// The item id drawn as the tab's icon.
    pub icon: String,
    /// Where the tab sits relative to an anchor tab id.
    pub order: TabOrder,
}

/// The creative mode tabs mods declared.
pub fn creative_tab_declarations() -> &'static [CreativeTabDeclaration] {
    installed().map_or(&[], |installed| &installed.creative_tabs)
}

/// Registration of new creative mode tabs
/// ([`Registrar::declare_creative_tab`](CreativeTabsRegistrar::declare_creative_tab)).
pub trait CreativeTabsRegistrar {
    /// Declare a creative mode tab: a bare `path` uses this mod's namespace
    /// (`cedar_works` of `example` is `example:cedar_works`), while an explicit
    /// valid `namespace:path` keeps its namespace. A `minecraft:` id refuses.
    ///
    /// Only both-side packages (and both-side served namespace suppliers) may
    /// declare creative tabs; other sides refuse because the client and server
    /// catalogs must agree.
    ///
    /// The tab joins the catalog build once, at load. Contents come only
    /// through [`build_creative_mode_tab_contents`](crate::Hooks::build_creative_mode_tab_contents):
    /// the declaring mod and other mods fill parent and search lists through
    /// the same [`CreativeTabOutput`](crate::CreativeTabOutput). An empty
    /// declared tab is hidden, as vanilla hides any empty category tab
    /// (`CreativeModeTab.shouldDisplay`). Ordering is relative
    /// ([`TabOrder::Before`] / [`TabOrder::After`] an anchor tab id), never an
    /// absolute index; two tabs anchored after the same tab keep declaration
    /// order on both sides. Search includes the new tab's search list.
    /// Feature-flag filtering and permission profiles apply unchanged; the
    /// Operator Items profile does not hide declared tabs.
    ///
    /// A malformed id, a `minecraft:` id, a duplicate among declared tabs, an
    /// empty title, a malformed icon or anchor id, or a wrong-side package
    /// refuses here, naming the mod. A duplicate against a vanilla or
    /// file-defined tab, an unknown icon (not a vanilla item and not any
    /// mod's declared or file item), or an unknown anchor refuses the load
    /// where the declarations join the catalog, naming the mod.
    fn declare_creative_tab(
        &mut self,
        tab: CreativeTab,
    ) -> Result<(), crate::CreativeTabRegistrationError>;
}
