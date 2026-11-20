/// A small fixed-capacity key/value map backed by a flat array of slots.
///
/// Replaces `heapless::FnvIndexMap`, which pulls in `hash32` → `byteorder`
/// (not `no_std`), unavailable on `x86_64-unknown-none`.
#[derive(Debug, Clone)]
pub struct FixedMap<K: PartialEq + Clone, V: Clone, const N: usize> {
    slots: [Option<(K, V)>; N],
}

impl<K: PartialEq + Clone, V: Clone, const N: usize> FixedMap<K, V, N> {
    pub const fn new() -> Self {
        Self { slots: [const { None }; N] }
    }

    /// Insert or replace `key` → `value`. Returns `Err(())` when the map is full.
    pub fn insert(&mut self, key: K, value: V) -> Result<(), ()> {
        for slot in self.slots.iter_mut() {
            if let Some((k, v)) = slot {
                if *k == key {
                    *v = value;
                    return Ok(());
                }
            }
        }
        for slot in self.slots.iter_mut() {
            if slot.is_none() {
                *slot = Some((key, value));
                return Ok(());
            }
        }
        Err(())
    }

    /// Lookup by key; `Q` may be a borrowed form of `K` (e.g. `&[u8]` for
    /// `K = [u8; N]`).
    pub fn get<Q>(&self, key: &Q) -> Option<&V>
    where
        K: core::borrow::Borrow<Q>,
        Q: PartialEq + ?Sized,
    {
        self.slots.iter().find_map(|slot| {
            slot.as_ref()
                .filter(|(k, _)| k.borrow() == key)
                .map(|(_, v)| v)
        })
    }

    pub fn contains_key<Q>(&self, key: &Q) -> bool
    where
        K: core::borrow::Borrow<Q>,
        Q: PartialEq + ?Sized,
    {
        self.get(key).is_some()
    }

    pub fn len(&self) -> usize {
        self.slots.iter().filter(|slot| slot.is_some()).count()
    }

    pub fn get_mut<Q>(&mut self, key: &Q) -> Option<&mut V>
    where
        K: core::borrow::Borrow<Q>,
        Q: PartialEq + ?Sized,
    {
        self.slots.iter_mut().find_map(|slot| {
            slot.as_mut()
                .filter(|(k, _)| k.borrow() == key)
                .map(|(_, v)| v)
        })
    }

    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.slots.iter().filter_map(|slot| slot.as_ref().map(|(_, v)| v))
    }

    pub fn remove<Q>(&mut self, key: &Q) -> Option<V>
    where
        K: core::borrow::Borrow<Q>,
        Q: PartialEq + ?Sized,
    {
        for slot in self.slots.iter_mut() {
            if let Some((k, _)) = slot {
                if k.borrow() == key {
                    return Some(core::mem::take(slot).unwrap().1);
                }
            }
        }
        None
    }
}
