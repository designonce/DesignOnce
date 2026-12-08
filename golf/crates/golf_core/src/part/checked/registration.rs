/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum CurveIdentity<K> {
    Free(usize),
    OnSurface {
        surface: K,
        shape: usize,
        pcurve: usize,
        depth: u8,
    },
}

impl CurveIdentity<Key<()>> {
    pub fn of(curve: &StoredCurve) -> Self {
        match curve {
            StoredCurve::Free(shape) => Self::Free(Arc::as_ptr(shape) as usize),
            StoredCurve::OnSurface {
                surface,
                pcurve,
                depth,
                ..
            } => Self::OnSurface {
                surface: surface.key.cast(),
                shape: Arc::as_ptr(&surface.pointer) as usize,
                pcurve: Arc::as_ptr(pcurve) as usize,
                depth: *depth,
            },
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Registration<K> {
    surfaces: BTreeMap<usize, BTreeSet<K>>,
    curves: BTreeMap<CurveIdentity<K>, BTreeSet<K>>,
    surface_ids: BTreeMap<K, usize>,
    curve_ids: BTreeMap<K, CurveIdentity<K>>,
}

impl<K> Default for Registration<K> {
    fn default() -> Self {
        Self {
            surfaces: BTreeMap::new(),
            curves: BTreeMap::new(),
            surface_ids: BTreeMap::new(),
            curve_ids: BTreeMap::new(),
        }
    }
}

impl<K: Copy + Ord> Registration<K> {
    pub fn surfaces(&self, shape: usize) -> impl Iterator<Item = K> + '_ {
        self.surfaces
            .get(&shape)
            .into_iter()
            .flat_map(|keys| keys.iter().copied())
    }

    pub fn curves(&self, identity: CurveIdentity<K>) -> impl Iterator<Item = K> + '_ {
        self.curves
            .get(&identity)
            .into_iter()
            .flat_map(|keys| keys.iter().copied())
    }

    pub fn surface(&mut self, key: K, shape: Option<usize>) {
        if let Some(old) = self.surface_ids.remove(&key)
            && let Some(keys) = self.surfaces.get_mut(&old)
        {
            keys.remove(&key);
            if keys.is_empty() {
                self.surfaces.remove(&old);
            }
        }
        if let Some(shape) = shape {
            self.surfaces.entry(shape).or_default().insert(key);
            self.surface_ids.insert(key, shape);
        }
    }

    pub fn curve(&mut self, key: K, identity: Option<CurveIdentity<K>>) {
        if let Some(old) = self.curve_ids.remove(&key)
            && let Some(keys) = self.curves.get_mut(&old)
        {
            keys.remove(&key);
            if keys.is_empty() {
                self.curves.remove(&old);
            }
        }
        if let Some(identity) = identity {
            self.curves.entry(identity).or_default().insert(key);
            self.curve_ids.insert(key, identity);
        }
    }
}

impl Batch<'_> {
    pub(super) fn registered_curve(
        &self,
        draft: &CurveDraft,
        registration: &Registration<Key<()>>,
    ) -> Option<DraftId> {
        let identity = self.curve_identity(draft)?;
        if let Some(id) = self.registration.curves(identity).next() {
            return Some(id);
        }
        let stored = match identity {
            CurveIdentity::Free(shape) => CurveIdentity::Free(shape),
            CurveIdentity::OnSurface {
                surface,
                shape,
                pcurve,
                depth,
            } => {
                if self.surfaces.contains_key(&surface) {
                    return None;
                }
                CurveIdentity::OnSurface {
                    surface: surface.existing()?,
                    shape,
                    pcurve,
                    depth,
                }
            }
        };
        registration
            .curves(stored)
            .find(|key| !self.curves.contains_key(&DraftId::Existing(*key)))
            .map(DraftId::Existing)
    }

    pub(super) fn curve_identity(&self, curve: &CurveDraft) -> Option<CurveIdentity<DraftId>> {
        match curve {
            CurveDraft::Free(shape) => Some(CurveIdentity::Free(Arc::as_ptr(shape) as usize)),
            CurveDraft::OnSurface {
                surface,
                pcurve,
                depth,
            } => {
                let shape = match self.surfaces.get(&surface.id) {
                    Some(shape) => shape.as_ref()?,
                    None => self
                        .operation
                        .working
                        .geometry
                        .surfaces
                        .get(surface.id.existing()?)?,
                };
                Some(CurveIdentity::OnSurface {
                    surface: surface.id,
                    shape: Arc::as_ptr(shape) as usize,
                    pcurve: Arc::as_ptr(pcurve) as usize,
                    depth: depth.unwrap_or_else(|| shape.depth().saturating_add(1)),
                })
            }
        }
    }

    pub(super) fn refresh_curve_registration(&mut self, surface: DraftId) {
        let changed = self
            .curves
            .iter()
            .filter_map(|(&id, draft)| match draft {
                Some(CurveDraft::OnSurface {
                    surface: support, ..
                }) if support.id == surface => Some((id, self.curve_identity(draft.as_ref()?))),
                _ => None,
            })
            .collect::<Vec<_>>();
        changed
            .into_iter()
            .for_each(|(id, identity)| self.registration.curve(id, identity));
    }
}

#[cfg(test)]
impl Registration<Key<()>> {
    pub(super) fn assert_records(&self, geometry: &Geometry) {
        let surface_ids = geometry
            .surfaces
            .iter()
            .map(|(k, v)| (k.cast(), Arc::as_ptr(v) as usize))
            .collect::<BTreeMap<_, _>>();
        let curve_ids = geometry
            .curves
            .iter()
            .map(|(k, v)| {
                let identity = match v.as_ref() {
                    StoredCurve::Free(shape) => CurveIdentity::Free(Arc::as_ptr(shape) as usize),
                    StoredCurve::OnSurface {
                        surface,
                        pcurve,
                        depth,
                        ..
                    } => CurveIdentity::OnSurface {
                        surface: surface.key.cast(),
                        shape: Arc::as_ptr(&surface.pointer) as usize,
                        pcurve: Arc::as_ptr(pcurve) as usize,
                        depth: *depth,
                    },
                };
                (k.cast(), identity)
            })
            .collect::<BTreeMap<_, _>>();
        fn inverse<T: Ord + Copy>(ids: &BTreeMap<Key<()>, T>) -> BTreeMap<T, BTreeSet<Key<()>>> {
            ids.iter().fold(BTreeMap::new(), |mut map, (&key, &id)| {
                map.entry(id).or_default().insert(key);
                map
            })
        }
        assert_eq!(self.surfaces, inverse(&surface_ids));
        assert_eq!(self.curves, inverse(&curve_ids));
        assert_eq!(self.surface_ids, surface_ids);
        assert_eq!(self.curve_ids, curve_ids);
    }
}
