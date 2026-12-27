//! Custom NBT data component type registrations (`Hooks::component_types`).

/// A custom NBT data component type registered by a mod in [`crate::Hooks::component_types`].
///
/// Use [`ComponentType::new`] (or `id.into()`) for an ordinary component type, and
/// [`ComponentType::per_stack_instance_identity`] when the component carries a per-stack
/// instance identifier that must not prevent stacking or duplicate across split/clone copies.
/// [`ComponentType::shared_value`] is for a value that copies of a stack share and a mod changes
/// in place, and [`ComponentType::cached_encoding`] for one that Java saves through its encoder
/// cache.
#[derive(Clone, Debug, PartialEq, Eq, sunrise_mod_api_macros::Wire)]
#[non_exhaustive]
pub struct ComponentType {
    /// Explicit `namespace:path` component ID (such as `"mymod:charge"`).
    pub id: String,
    /// Opt-in per-stack instance identity semantics:
    /// - **Stacking:** ignored by stack-merging equality (`ItemStack.isSameItemSameComponents`),
    ///   so a stack carrying this component merges with an otherwise identical stack with or
    ///   without one; damage and ordinary component differences still prevent merging.
    /// - **Copying:** preserved on whole-stack moves, ordinary copies, saves and network round
    ///   trips, and stripped only from the newly created stack on a partial split
    ///   (`ItemStack.split`) or creative middle-click clone (`Slot.safeClone`).
    /// - **Sync:** still compared by container slot listeners, remote slots, equipment change
    ///   sync and hashed-stack verification so an ID assigned without a count change reaches
    ///   the client.
    pub per_stack_instance_identity: bool,
    /// Opt-in shared mutable values, as a Java component value is one object that copies of a
    /// stack refer to:
    /// - **Identity:** setting the component, or reading it from a save or a packet, makes a new
    ///   value; every copy of that stack shares it, including the server's record of what each
    ///   client was last sent. Read it with [`ItemStack::shared`](crate::ItemStack::shared).
    /// - **In-place change:** [`SharedComponent::mutate`](crate::SharedComponent::mutate) changes
    ///   it for all of them at once, and by itself sends no slot update.
    /// - **Equality:** stacks still compare by value, so a newly set value is sent where it
    ///   differs from the last one sent.
    pub shared_value: bool,
    /// Opt-in `DataComponentType.Builder.cacheEncoding()`, with what its cache compares of a value:
    /// - **Saving:** saved stacks (inventories, containers, item entities, `/data get`) write the
    ///   form first saved for an equal key, even after the value has changed. Only a changed key,
    ///   or the entry's loss, saves the value as it is.
    /// - **Lifetime:** the cache holds the 512 entries used last, shared with the built-in
    ///   components that Java caches. It survives `/reload`, starts empty with each world and is
    ///   never saved.
    /// - **Scope:** the key decides nothing else. Reads, packets, stacking and slot updates use
    ///   the value, and so does [`ItemStack::to_nbt`](crate::ItemStack::to_nbt).
    pub cached_encoding: Option<EncodingKey>,
}

/// What the encoder cache compares of a component's value: the fields that the Java value's
/// `equals` and `hashCode` read ([`ComponentType::cached_encoding`]). They read the same ones, both
/// of the value as it is now, unless [`EncodingKey::hashed_by`] or
/// [`EncodingKey::hashed_at_creation`] says otherwise.
#[derive(Clone, Debug, PartialEq, Eq, sunrise_mod_api_macros::Wire)]
#[non_exhaustive]
pub enum EncodingKey {
    /// The whole value, as a Java record compares.
    Value,
    /// These fields of a compound value, by their saved names; one that is absent equals only
    /// another absent one. Values that differ only in other fields share one saved form. A value
    /// that is no compound is compared whole.
    Fields(Vec<String>),
    /// A value whose `hashCode` reads other fields than its `equals`, or reads them only once. Build
    /// it with [`EncodingKey::hashed_by`] and [`EncodingKey::hashed_at_creation`].
    HashedApart {
        /// The fields that `equals` compares, None for the whole value.
        equals: Option<Vec<String>>,
        /// The fields that `hashCode` reads, None for those of `equals`.
        hash: Option<Vec<String>>,
        /// Whether the hash is the one the value had when it was made.
        at_creation: bool,
    },
}

impl EncodingKey {
    /// This key for a value whose `hashCode` reads only `fields`, as `ItemStack`'s leaves out the
    /// count that its `matches` compares. The cache finds an entry by the hash its value had when
    /// it was saved, then compares the value as it is now, so a field changed in place that only
    /// `equals` reads still finds the form saved before the change. Such an entry also answers
    /// another value that equals the changed one.
    pub fn hashed_by<S: Into<String>>(self, fields: impl IntoIterator<Item = S>) -> Self {
        let (equals, _, at_creation) = self.into_parts();
        Self::HashedApart {
            equals,
            hash: Some(fields.into_iter().map(Into::into).collect()),
            at_creation,
        }
    }

    /// This key for a class that computes its hash once, in its constructor, while `equals` reads
    /// the value as it is now. A [`shared_value`](ComponentType::shared_value) then keeps its first
    /// hash through every [`SharedComponent::mutate`](crate::SharedComponent::mutate), so once
    /// saved it finds that form whatever changes in it. A value set anew, or read from a save or a
    /// packet, is a new object with a hash of its own. Without `shared_value` nothing changes in
    /// place, and this has no effect.
    pub fn hashed_at_creation(self) -> Self {
        let (equals, hash, _) = self.into_parts();
        Self::HashedApart {
            equals,
            hash,
            at_creation: true,
        }
    }

    fn into_parts(self) -> (Option<Vec<String>>, Option<Vec<String>>, bool) {
        match self {
            Self::Value => (None, None, false),
            Self::Fields(names) => (Some(names), None, false),
            Self::HashedApart {
                equals,
                hash,
                at_creation,
            } => (equals, hash, at_creation),
        }
    }
}

impl ComponentType {
    /// Create an ordinary custom component type registration for `id`.
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            per_stack_instance_identity: false,
            shared_value: false,
            cached_encoding: None,
        }
    }

    /// Mark this component type as a per-stack instance identity.
    pub fn per_stack_instance_identity(mut self) -> Self {
        self.per_stack_instance_identity = true;
        self
    }

    /// Share this component type's values between copies of a stack.
    pub fn shared_value(mut self) -> Self {
        self.shared_value = true;
        self
    }

    /// Save this component type's values through the encoder cache, keyed by `key`.
    pub fn cached_encoding(mut self, key: EncodingKey) -> Self {
        self.cached_encoding = Some(key);
        self
    }
}

impl From<String> for ComponentType {
    fn from(id: String) -> Self {
        Self::new(id)
    }
}

impl From<&str> for ComponentType {
    fn from(id: &str) -> Self {
        Self::new(id)
    }
}
