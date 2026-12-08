//! Global spring registry and lazy per-window frame driver (`MotionSystem`).

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use gpui::{App, EntityId, Global, Window, WindowId};

use super::presets::SpringPreset;
use super::reduced::{reduced_motion, MotionKind, MotionPolicy};
use super::spring::Spring;

/// Unique spring identifier scoped by owning GPUI entity, surface name, and optional slot hash.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SpringKey {
    /// Owning GPUI entity notified when this spring steps.
    pub owner: EntityId,
    /// Static surface namespace (e.g., `"modal_card"`, `"sidebar_width"`).
    pub name: &'static str,
    /// Dynamic item discriminator (0 for singleton surfaces).
    pub slot: u64,
}

impl SpringKey {
    /// Constructs a singleton spring key (`slot = 0`) for `owner` and `name`.
    pub fn new(owner: EntityId, name: &'static str) -> Self {
        Self {
            owner,
            name,
            slot: 0,
        }
    }

    /// Constructs a slot-scoped spring key for dynamic collections (chips, tool folds, etc.).
    pub fn for_slot(owner: EntityId, name: &'static str, slot: u64) -> Self {
        Self { owner, name, slot }
    }
}

struct SpringEntry {
    spring: Spring,
    window_id: WindowId,
    /// Motion-system clock at the last retarget, used to pick eviction victims.
    age: u64,
}

/// Registry cap. Reveal keys are scoped per tool call and per work step, so a
/// long session would otherwise keep every settled spring for the app run.
/// Evicting settled entries is invisible: each reveal call site re-applies its
/// model state through `ensure`/`set` (or reads a matching `value_or` default)
/// before sampling, so a missing key is re-seeded at the resting value.
const SPRING_REGISTRY_CAP: usize = 4096;

/// Prune only once the registry overflows by a quarter. Otherwise a saturated
/// registry would scan every spring (and rebuild the animating set) on every
/// single retarget, which is exactly the per-frame cost this avoids.
const SPRING_REGISTRY_HIGH_WATER: usize = SPRING_REGISTRY_CAP + SPRING_REGISTRY_CAP / 4;

struct FrameDriver {
    scheduled: bool,
    last_tick: Instant,
}

thread_local! {
    /// Mirror of the installed policy's [`MotionPolicy::allows_ambient`] for
    /// render helpers that get no `App` (sidebar rows, home chips). GPUI runs
    /// an app on a single thread, so a thread-local tracks the policy of the
    /// app on this thread.
    static AMBIENT_ALLOWED: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// Whether decorative loops may run under the current thread's motion policy.
pub fn ambient_allowed() -> bool {
    AMBIENT_ALLOWED.with(std::cell::Cell::get)
}

fn mirror_policy(policy: MotionPolicy) {
    AMBIENT_ALLOWED.with(|cell| cell.set(policy.allows_ambient()));
}

/// GPUI global managing all active Tier B springs and per-window `on_next_frame` drivers.
pub struct MotionSystem {
    springs: HashMap<SpringKey, SpringEntry>,
    /// Settled springs stay registered (their value is the render default once
    /// removed would change), so the frame driver walks only these per-window
    /// active keys instead of the whole registry every frame.
    active: HashMap<WindowId, HashSet<SpringKey>>,
    drivers: HashMap<WindowId, FrameDriver>,
    measured_heights: HashMap<SpringKey, f32>,
    policy: MotionPolicy,
    /// Monotonic stamp handed to each retargeted spring; orders eviction.
    clock: u64,
}

impl Global for MotionSystem {}

impl Default for MotionSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl MotionSystem {
    /// Initializes a `MotionSystem` seeded from the operating system's reduced-motion setting.
    pub fn new() -> Self {
        mirror_policy(MotionPolicy::new(reduced_motion()));
        Self {
            springs: HashMap::new(),
            active: HashMap::new(),
            drivers: HashMap::new(),
            measured_heights: HashMap::new(),
            policy: MotionPolicy::new(reduced_motion()),
            clock: 0,
        }
    }

    /// Initializes a `MotionSystem` with an explicit [`MotionPolicy`] (used by tests and overrides).
    pub fn with_policy(policy: MotionPolicy) -> Self {
        mirror_policy(policy);
        Self {
            springs: HashMap::new(),
            active: HashMap::new(),
            drivers: HashMap::new(),
            measured_heights: HashMap::new(),
            policy,
            clock: 0,
        }
    }

    /// Returns `true` if `key` is currently registered in the global `MotionSystem`.
    pub fn has(cx: &App, key: SpringKey) -> bool {
        cx.try_global::<Self>()
            .is_some_and(|system| system.springs.contains_key(&key))
    }

    /// Returns the active [`MotionPolicy`], falling back to the OS probe if uninitialized.
    pub fn policy(cx: &App) -> MotionPolicy {
        cx.try_global::<Self>().map_or_else(
            || MotionPolicy::new(reduced_motion()),
            |system| system.policy,
        )
    }

    /// Convenience helper returning whether reduced motion is currently active.
    pub fn is_reduced(cx: &App) -> bool {
        Self::policy(cx).is_reduced()
    }

    /// Whether decorative loops (breathing glows, pulsing dots) may run.
    pub fn allows_ambient(cx: &App) -> bool {
        Self::policy(cx).allows_ambient()
    }

    /// Updates the global [`MotionPolicy`], snapping active springs and notifying their owners.
    pub fn set_policy(cx: &mut App, policy: MotionPolicy) {
        if !cx.has_global::<Self>() {
            cx.set_global(Self::with_policy(policy));
            return;
        }
        let owners = cx.global_mut::<Self>().apply_policy(policy);
        for owner in owners {
            cx.notify(owner);
        }
    }

    fn apply_policy(&mut self, policy: MotionPolicy) -> Vec<EntityId> {
        if self.policy == policy {
            return Vec::new();
        }
        self.policy = policy;
        mirror_policy(policy);
        let mut owners = Vec::new();
        for (key, entry) in self.springs.iter_mut() {
            let was_active = !entry.spring.is_settled();
            let target = entry.spring.target();
            entry.spring.snap(target);
            if was_active {
                owners.push(key.owner);
            }
        }
        self.active.clear();
        owners
    }

    /// Reads the current value of `key`, defaulting to `1.0` when unregistered.
    pub fn value(cx: &App, key: SpringKey) -> f32 {
        Self::value_or(cx, key, 1.0)
    }

    /// Reads the current value of `key`, returning `default` when unregistered.
    pub fn value_or(cx: &App, key: SpringKey, default: f32) -> f32 {
        cx.try_global::<Self>()
            .and_then(|system| system.springs.get(&key))
            .map_or(default, |entry| entry.spring.value())
    }

    /// Returns `true` if `key` is unregistered or has settled at its target.
    pub fn is_settled(cx: &App, key: SpringKey) -> bool {
        cx.try_global::<Self>()
            .and_then(|system| system.springs.get(&key))
            .is_none_or(|entry| entry.spring.is_settled())
    }

    /// Removes `key` from the spring map once a transient surface unmounts.
    pub fn remove(cx: &mut App, key: SpringKey) {
        if cx.has_global::<Self>() {
            let system = cx.global_mut::<Self>();
            if let Some(entry) = system.springs.remove(&key) {
                system.forget(key, entry.window_id);
            }
            system.measured_heights.remove(&key);
        }
    }

    /// Tracks `key` as animating for `window_id` so the frame driver can skip settled springs.
    fn remember(&mut self, key: SpringKey, window_id: WindowId) {
        self.active.entry(window_id).or_default().insert(key);
    }

    /// Drops `key` from the active set for `window_id`, reclaiming empty windows.
    fn forget(&mut self, key: SpringKey, window_id: WindowId) {
        if let Some(keys) = self.active.get_mut(&window_id) {
            keys.remove(&key);
        }
        if self
            .active
            .get(&window_id)
            .is_some_and(|keys| keys.is_empty())
        {
            self.active.remove(&window_id);
        }
    }

    /// Reconciles the active set with whether `key`'s spring is still stepping.
    fn sync_active(&mut self, key: SpringKey, window_id: WindowId) {
        let stepping = self
            .springs
            .get(&key)
            .is_some_and(|entry| !entry.spring.is_settled());
        if stepping {
            self.remember(key, window_id);
        } else {
            self.forget(key, window_id);
        }
    }

    /// Stamps `key` as the most recently retargeted spring and trims the
    /// registry back under its cap by dropping the coldest settled entries.
    fn touch(&mut self, key: SpringKey) {
        self.clock += 1;
        let age = self.clock;
        if let Some(entry) = self.springs.get_mut(&key) {
            entry.age = age;
        }
        self.prune_settled();
    }

    fn prune_settled(&mut self) {
        if self.springs.len() <= SPRING_REGISTRY_HIGH_WATER {
            return;
        }
        let animating: HashSet<SpringKey> = self.active.values().flatten().copied().collect();
        let overflow = self.springs.len() - SPRING_REGISTRY_CAP;
        let mut cold: Vec<(u64, SpringKey)> = self
            .springs
            .iter()
            .filter(|(key, entry)| entry.spring.is_settled() && !animating.contains(key))
            .map(|(key, entry)| (entry.age, *key))
            .collect();
        cold.sort_unstable_by_key(|(age, _)| *age);
        for (_, key) in cold.into_iter().take(overflow) {
            if let Some(entry) = self.springs.remove(&key) {
                self.forget(key, entry.window_id);
            }
            self.measured_heights.remove(&key);
        }
    }

    /// Records the latest expanded natural height (in logical pixels) for a collapsible reveal.
    pub fn set_measured_height(cx: &mut App, key: SpringKey, height: f32) {
        if height > 0.0 {
            cx.default_global::<Self>()
                .measured_heights
                .insert(key, height);
        }
    }

    /// Returns the last measured expanded height for `key`, if any.
    pub fn measured_height(cx: &App, key: SpringKey) -> Option<f32> {
        cx.try_global::<Self>()
            .and_then(|system| system.measured_heights.get(&key).copied())
    }

    /// Immediately sets and settles `key` at `target` without scheduling a frame tick.
    pub fn snap(
        window: &mut Window,
        cx: &mut App,
        key: SpringKey,
        target: f32,
        preset: SpringPreset,
    ) {
        let window_id = window.window_handle().window_id();
        let system = cx.default_global::<Self>();
        let previous_window = system.springs.get(&key).map(|entry| entry.window_id);
        let entry = system.springs.entry(key).or_insert_with(|| SpringEntry {
            spring: Spring::new(target, preset),
            window_id,
            age: 0,
        });
        entry.window_id = window_id;
        entry.spring.snap(target);
        if let Some(old) = previous_window.filter(|old| *old != window_id) {
            system.forget(key, old);
        }
        system.forget(key, window_id);
        system.touch(key);
    }

    /// Retargets a spatial spring (`MotionKind::Spatial`), snapping immediately when reduced motion is enabled.
    pub fn set_target(
        window: &mut Window,
        cx: &mut App,
        key: SpringKey,
        target: f32,
        preset: SpringPreset,
    ) {
        Self::set_target_for_kind(window, cx, key, target, preset, MotionKind::Spatial);
    }

    /// Retargets an opacity spring (`MotionKind::Opacity`), shortening to [`super::REDUCED_OPACITY_FADE`] under reduced motion.
    pub fn set_opacity_target(
        window: &mut Window,
        cx: &mut App,
        key: SpringKey,
        target: f32,
        preset: SpringPreset,
    ) {
        Self::set_target_for_kind(window, cx, key, target, preset, MotionKind::Opacity);
    }

    fn set_target_for_kind(
        window: &mut Window,
        cx: &mut App,
        key: SpringKey,
        target: f32,
        preset: SpringPreset,
        kind: MotionKind,
    ) {
        let window_id = window.window_handle().window_id();
        let changed = cx
            .default_global::<Self>()
            .retarget_for_window(window_id, key, target, preset, kind);
        if !changed {
            return;
        }

        let active = cx.global::<Self>().driver_active(window_id);
        if active {
            cx.global_mut::<Self>().schedule_window(window, window_id);
        }
        cx.notify(key.owner);
    }

    fn retarget_for_window(
        &mut self,
        window_id: WindowId,
        key: SpringKey,
        target: f32,
        preset: SpringPreset,
        kind: MotionKind,
    ) -> bool {
        let current = self
            .springs
            .get(&key)
            .map_or(0.0, |entry| entry.spring.value());
        let previous_window = self.springs.get(&key).map(|entry| entry.window_id);
        let preset = self.policy.preset(kind, preset);
        let entry = self.springs.entry(key).or_insert_with(|| SpringEntry {
            spring: Spring::new(current, preset),
            window_id,
            age: 0,
        });
        entry.window_id = window_id;
        let changed = if self.policy.snaps(kind) {
            let changed = entry.spring.value() != target;
            entry.spring.snap(target);
            changed
        } else {
            entry.spring.retarget(target, preset)
        };
        if let Some(old) = previous_window.filter(|old| *old != window_id) {
            self.forget(key, old);
        }
        self.sync_active(key, window_id);
        self.touch(key);
        changed
    }

    /// Returns `true` if any spring assigned to `window_id` has not yet settled.
    pub fn driver_active(&self, window_id: WindowId) -> bool {
        self.active
            .get(&window_id)
            .is_some_and(|keys| !keys.is_empty())
    }

    fn schedule_window(&mut self, window: &mut Window, window_id: WindowId) {
        let should_schedule = self
            .drivers
            .get(&window_id)
            .is_none_or(|driver| !driver.scheduled);
        if !should_schedule {
            return;
        }
        self.drivers.insert(
            window_id,
            FrameDriver {
                scheduled: true,
                last_tick: Instant::now(),
            },
        );
        window.on_next_frame(Self::on_frame);
        window.refresh();
    }

    fn on_frame(window: &mut Window, cx: &mut App) {
        let window_id = window.window_handle().window_id();
        let now = Instant::now();
        let (owners, active) = {
            let system = cx.default_global::<Self>();
            let Some(driver) = system.drivers.get_mut(&window_id) else {
                return;
            };
            let dt = now.saturating_duration_since(driver.last_tick);
            driver.last_tick = now;
            let owners = system.tick(window_id, dt);
            let active = system.driver_active(window_id);
            (owners, active)
        };

        if active {
            {
                let system = cx.global_mut::<Self>();
                if let Some(driver) = system.drivers.get_mut(&window_id) {
                    driver.scheduled = false;
                }
            }
            cx.global_mut::<Self>().schedule_window(window, window_id);
        } else {
            cx.global_mut::<Self>().drivers.remove(&window_id);
        }
        for owner in owners {
            cx.notify(owner);
        }
    }

    /// Steps all unsettled springs for `window_id` by `dt` and returns affected entity IDs.
    pub fn tick(&mut self, window_id: WindowId, dt: Duration) -> HashSet<EntityId> {
        let mut owners = HashSet::new();
        let Some(keys) = self
            .active
            .get(&window_id)
            .map(|keys| keys.iter().copied().collect::<Vec<_>>())
        else {
            return owners;
        };
        for key in keys {
            let settled = match self.springs.get_mut(&key) {
                Some(entry) if entry.window_id == window_id => {
                    if entry.spring.is_settled() {
                        true
                    } else {
                        entry.spring.step(dt);
                        owners.insert(key.owner);
                        entry.spring.is_settled()
                    }
                }
                _ => true,
            };
            if settled {
                self.forget(key, window_id);
            }
        }
        owners
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::motion::{SMOOTH, SNAPPY};
    use core::prelude::v1::test;

    fn key(owner: u64, name: &'static str) -> SpringKey {
        SpringKey::new(EntityId::from(owner), name)
    }

    #[test]
    fn synthetic_frames_settle_and_stop_notifying() {
        let mut system = MotionSystem::new();
        system.policy = MotionPolicy::new(false);
        let window_id = WindowId::from(1);
        let modal = key(10, "modal");
        assert!(system.retarget_for_window(window_id, modal, 1.0, SMOOTH, MotionKind::Spatial));

        let mut frames = 0;
        while system.driver_active(window_id) && frames < 600 {
            assert!(system
                .tick(window_id, Duration::from_millis(16))
                .contains(&modal.owner));
            frames += 1;
        }
        assert!(!system.driver_active(window_id));
        assert!((system.springs[&modal].spring.value() - 1.0).abs() < 1e-6);
        assert!(system.tick(window_id, Duration::from_millis(16)).is_empty());
    }

    #[test]
    fn settled_springs_leave_the_active_index_empty() {
        let mut system = MotionSystem::new();
        system.policy = MotionPolicy::new(false);
        let window_id = WindowId::from(1);
        for slot in 0..200u64 {
            let key = SpringKey::for_slot(EntityId::from(10), "reveal_spatial", slot);
            system.retarget_for_window(window_id, key, 1.0, SMOOTH, MotionKind::Spatial);
            let mut frames = 0;
            while system.driver_active(window_id) && frames < 600 {
                system.tick(window_id, Duration::from_millis(16));
                frames += 1;
            }
        }
        assert!(!system.driver_active(window_id));
        assert!(system.active.is_empty());
        assert_eq!(system.springs.len(), 200);
    }

    #[test]
    fn registry_stays_under_its_cap() {
        let mut system = MotionSystem::with_policy(MotionPolicy::new(true));
        let window_id = WindowId::from(1);
        let slots = (SPRING_REGISTRY_HIGH_WATER * 2) as u64;
        for slot in 0..slots {
            let key = SpringKey::for_slot(EntityId::from(10), "reveal_spatial", slot);
            system.measured_heights.insert(key, 12.0);
            system.retarget_for_window(window_id, key, 1.0, SMOOTH, MotionKind::Spatial);
            assert!(system.springs.len() <= SPRING_REGISTRY_HIGH_WATER);
        }
        assert!(
            system.springs.len() < slots as usize,
            "settled keys evicted"
        );
        assert!(system.measured_heights.len() <= system.springs.len());
        let newest = SpringKey::for_slot(EntityId::from(10), "reveal_spatial", slots - 1);
        let oldest = SpringKey::for_slot(EntityId::from(10), "reveal_spatial", 0);
        assert!(system.springs.contains_key(&newest), "freshest key kept");
        assert!(!system.springs.contains_key(&oldest), "coldest key evicted");
    }

    #[test]
    fn animating_springs_are_never_evicted() {
        let mut system = MotionSystem::with_policy(MotionPolicy::new(true));
        let window_id = WindowId::from(1);
        for slot in 0..SPRING_REGISTRY_HIGH_WATER as u64 + 1 {
            let key = SpringKey::for_slot(EntityId::from(10), "reveal_spatial", slot);
            system.retarget_for_window(window_id, key, 1.0, SMOOTH, MotionKind::Spatial);
        }
        assert_eq!(system.springs.len(), SPRING_REGISTRY_CAP);

        // The reduced-motion policy above settles every key; switch to full
        // motion so the next keys stay mid-flight and must survive eviction.
        system.policy = MotionPolicy::new(false);
        let live: Vec<SpringKey> = (0..(SPRING_REGISTRY_HIGH_WATER - SPRING_REGISTRY_CAP + 1)
            as u64)
            .map(|slot| SpringKey::for_slot(EntityId::from(10), "reveal_opacity", slot))
            .collect();
        for key in &live {
            system.retarget_for_window(window_id, *key, 1.0, SMOOTH, MotionKind::Opacity);
        }
        assert!(live.iter().all(|key| system.springs.contains_key(key)));
        assert!(live
            .iter()
            .all(|key| !system.springs[key].spring.is_settled()));
        assert_eq!(system.springs.len(), SPRING_REGISTRY_CAP);
        assert!(system.driver_active(window_id));
    }

    #[test]
    fn retargeting_reuses_the_live_spring() {
        let mut system = MotionSystem::new();
        system.policy = MotionPolicy::new(false);
        let window_id = WindowId::from(1);
        let card = key(10, "card");
        system.retarget_for_window(window_id, card, 1.0, SMOOTH, MotionKind::Spatial);
        system.tick(window_id, Duration::from_millis(32));
        let value = system.springs[&card].spring.value();
        let velocity = system.springs[&card].spring.velocity();

        system.retarget_for_window(window_id, card, 0.0, SNAPPY, MotionKind::Spatial);
        assert_eq!(system.springs[&card].spring.value(), value);
        assert_eq!(system.springs[&card].spring.velocity(), velocity);
        assert_eq!(system.springs[&card].spring.target(), 0.0);
    }

    #[test]
    fn policy_changes_settle_active_springs_and_notify_owners() {
        let mut system = MotionSystem::with_policy(MotionPolicy::new(false));
        let window_id = WindowId::from(1);
        let modal = key(10, "modal");
        system.retarget_for_window(window_id, modal, 1.0, SMOOTH, MotionKind::Spatial);
        system.tick(window_id, Duration::from_millis(16));
        assert!(system.driver_active(window_id));

        let owners = system.apply_policy(MotionPolicy::new(true));
        assert_eq!(owners, vec![modal.owner]);
        assert!(!system.driver_active(window_id));
        assert_eq!(system.springs[&modal].spring.value(), 1.0);
        assert!(system.apply_policy(MotionPolicy::new(true)).is_empty());
    }

    #[test]
    fn spring_keys_are_namespaced_by_owner_and_name() {
        let mut system = MotionSystem::new();
        system.policy = MotionPolicy::new(false);
        let window_id = WindowId::from(1);
        let first = key(10, "opacity");
        let second = key(10, "position");
        let other_owner = key(11, "opacity");
        for entry in [first, second, other_owner] {
            let target = match entry {
                SpringKey { owner, name, .. } if owner == first.owner && name == first.name => 1.0,
                SpringKey { owner, name, .. } if owner == second.owner && name == second.name => {
                    0.5
                }
                _ => 0.25,
            };
            system.retarget_for_window(window_id, entry, target, SMOOTH, MotionKind::Spatial);
        }
        system.tick(window_id, Duration::from_millis(16));
        assert_ne!(
            system.springs[&first].spring.value(),
            system.springs[&second].spring.value()
        );
        assert_ne!(
            system.springs[&first].spring.value(),
            system.springs[&other_owner].spring.value()
        );
    }

    #[test]
    fn press_springs_are_isolated_and_release_retargets_in_place() {
        let mut system = MotionSystem::new();
        system.policy = MotionPolicy::new(false);
        let window_id = WindowId::from(1);
        let approve = key(10, "approval_approve_press");
        let deny = key(10, "approval_deny_press");
        system.retarget_for_window(window_id, approve, 1.0, SNAPPY, MotionKind::Spatial);
        system.tick(window_id, Duration::from_millis(16));
        let pressed = system.springs[&approve].spring.value();
        assert!(pressed > 0.0);

        system.retarget_for_window(window_id, deny, 1.0, SNAPPY, MotionKind::Spatial);
        assert_eq!(system.springs[&approve].spring.value(), pressed);
        assert_eq!(system.springs[&deny].spring.value(), 0.0);

        system.retarget_for_window(window_id, approve, 0.0, SNAPPY, MotionKind::Spatial);
        assert_eq!(system.springs[&approve].spring.value(), pressed);
        assert_eq!(system.springs[&approve].spring.target(), 0.0);
        assert_eq!(system.springs[&deny].spring.target(), 1.0);
    }

    #[test]
    fn drivers_only_advance_their_own_window() {
        let mut system = MotionSystem::new();
        system.policy = MotionPolicy::new(false);
        let first_window = WindowId::from(1);
        let second_window = WindowId::from(2);
        let first = key(10, "first");
        let second = key(11, "second");
        system.retarget_for_window(first_window, first, 1.0, SMOOTH, MotionKind::Spatial);
        system.retarget_for_window(second_window, second, 1.0, SMOOTH, MotionKind::Spatial);

        assert!(system
            .tick(first_window, Duration::from_millis(16))
            .contains(&first.owner));
        assert_eq!(system.springs[&second].spring.value(), 0.0);
        assert!(system.driver_active(second_window));
    }

    #[test]
    fn reduced_motion_snaps_space_and_fades_opacity() {
        let mut system = MotionSystem::new();
        system.policy = MotionPolicy::new(true);
        let window_id = WindowId::from(1);
        let position = key(10, "position");
        let opacity = key(10, "opacity");
        system.retarget_for_window(window_id, position, 1.0, SMOOTH, MotionKind::Spatial);
        assert_eq!(system.springs[&position].spring.value(), 1.0);
        assert!(!system.driver_active(window_id));

        system.retarget_for_window(window_id, opacity, 1.0, SMOOTH, MotionKind::Opacity);
        assert!(system.driver_active(window_id));
        assert_eq!(
            system.springs[&opacity].spring.preset().duration,
            super::super::REDUCED_OPACITY_FADE.as_secs_f32()
        );
    }
}
