//! Core-side registration and updates for libretro's standard option API.
//! The ABI layouts follow `libretro.h`; frontends copy registration payloads
//! during the callback, so this module need not keep temporary C arrays alive.
use crate::abi::Environment;
use std::{
    collections::{HashMap, HashSet},
    ffi::{CStr, CString, c_char, c_void},
    ptr,
};

const GET_VARIABLE: u32 = 15;
const SET_VARIABLES: u32 = 16;
const GET_VARIABLE_UPDATE: u32 = 17;
const GET_CORE_OPTIONS_VERSION: u32 = 52;
const SET_CORE_OPTIONS: u32 = 53;
const SET_CORE_OPTIONS_V2: u32 = 67;
const MAX_VALUES: usize = 128;

/// A group of options displayed together by frontends that support categories.
#[derive(Debug, Clone, Copy)]
pub struct OptionCategory {
    /// A nonempty ASCII identifier using letters, digits, underscores or dashes.
    pub key: &'static CStr,
    pub label: &'static CStr,
    pub description: Option<&'static CStr>,
}

/// A selectable stored value and its optional user-facing label.
#[derive(Debug, Clone, Copy)]
pub struct OptionValue {
    pub value: &'static CStr,
    pub label: Option<&'static CStr>,
}

/// An enum-like option exposed to the frontend. The adapter supports modern
/// definitions and falls back to the legacy description-and-values convention.
#[derive(Debug, Clone, Copy)]
pub struct OptionDefinition {
    /// A nonempty ASCII identifier, conventionally prefixed by the core name.
    pub key: &'static CStr,
    pub label: &'static CStr,
    pub description: Option<&'static CStr>,
    pub category: Option<&'static CStr>,
    /// Up to 128 nonempty, unique values. Use no `|` for legacy compatibility.
    pub values: &'static [OptionValue],
    /// Must match one of the declared values.
    pub default: &'static CStr,
}

#[repr(C)]
struct Variable {
    key: *const c_char,
    value: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RawValue {
    value: *const c_char,
    label: *const c_char,
}

const NO_VALUE: RawValue = RawValue {
    value: ptr::null(),
    label: ptr::null(),
};

#[repr(C)]
struct RawDefinitionV1 {
    key: *const c_char,
    desc: *const c_char,
    info: *const c_char,
    values: [RawValue; MAX_VALUES],
    default_value: *const c_char,
}

#[repr(C)]
struct RawCategory {
    key: *const c_char,
    desc: *const c_char,
    info: *const c_char,
}

#[repr(C)]
struct RawDefinitionV2 {
    key: *const c_char,
    desc: *const c_char,
    desc_categorized: *const c_char,
    info: *const c_char,
    info_categorized: *const c_char,
    category_key: *const c_char,
    values: [RawValue; MAX_VALUES],
    default_value: *const c_char,
}

#[repr(C)]
struct RawOptionsV2 {
    categories: *mut RawCategory,
    definitions: *mut RawDefinitionV2,
}

fn optional(value: Option<&CStr>) -> *const c_char {
    value.map_or(ptr::null(), CStr::as_ptr)
}

fn valid_key(value: &CStr) -> bool {
    let bytes = value.to_bytes();
    !bytes.is_empty()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn valid_definitions(definitions: &[OptionDefinition]) -> impl Iterator<Item = &OptionDefinition> {
    let mut keys = HashSet::new();
    definitions.iter().filter(move |def| {
        valid_key(def.key)
            && !def.label.is_empty()
            && !def.values.is_empty()
            && def.values.len() <= MAX_VALUES
            && def.values.iter().any(|v| v.value == def.default)
            && {
                let mut values = HashSet::new();
                def.values
                    .iter()
                    .all(|v| !v.value.is_empty() && values.insert(v.value))
            }
            && keys.insert(def.key)
    })
}

fn raw_values(def: &OptionDefinition) -> [RawValue; MAX_VALUES] {
    let mut raw = [NO_VALUE; MAX_VALUES];
    for (slot, choice) in raw.iter_mut().zip(def.values) {
        *slot = RawValue {
            value: choice.value.as_ptr(),
            label: optional(choice.label),
        };
    }
    raw
}

fn send<T>(env: Environment, cmd: u32, data: &mut T) -> bool {
    // SAFETY: All callers construct the ABI type expected for this command.
    unsafe { env(cmd, ptr::from_mut(data).cast::<c_void>()) }
}

pub(crate) fn register(
    env: Environment,
    categories: &[OptionCategory],
    definitions: &[OptionDefinition],
) {
    let definitions: Vec<_> = valid_definitions(definitions).collect();
    if definitions.is_empty() {
        return;
    }
    let mut version = 0_u32;
    if !send(env, GET_CORE_OPTIONS_VERSION, &mut version) {
        version = 0;
    }
    if version >= 2 {
        let mut category_keys = HashSet::new();
        let mut raw_categories: Vec<_> = categories
            .iter()
            .filter(|c| valid_key(c.key) && !c.label.is_empty() && category_keys.insert(c.key))
            .map(|c| RawCategory {
                key: c.key.as_ptr(),
                desc: c.label.as_ptr(),
                info: optional(c.description),
            })
            .collect();
        if !raw_categories.is_empty() {
            raw_categories.push(RawCategory {
                key: ptr::null(),
                desc: ptr::null(),
                info: ptr::null(),
            });
        }
        let mut raw_definitions: Vec<_> = definitions
            .into_iter()
            .map(|d| RawDefinitionV2 {
                key: d.key.as_ptr(),
                desc: d.label.as_ptr(),
                desc_categorized: ptr::null(),
                info: optional(d.description),
                info_categorized: ptr::null(),
                category_key: optional(d.category.filter(|key| category_keys.contains(key))),
                values: raw_values(d),
                default_value: d.default.as_ptr(),
            })
            .collect();
        raw_definitions.push(RawDefinitionV2 {
            key: ptr::null(),
            desc: ptr::null(),
            desc_categorized: ptr::null(),
            info: ptr::null(),
            info_categorized: ptr::null(),
            category_key: ptr::null(),
            values: [NO_VALUE; MAX_VALUES],
            default_value: ptr::null(),
        });
        let mut options = RawOptionsV2 {
            categories: if raw_categories.is_empty() {
                ptr::null_mut()
            } else {
                raw_categories.as_mut_ptr()
            },
            definitions: raw_definitions.as_mut_ptr(),
        };
        // Version negotiation establishes support. A false result says the
        // frontend doesn't display categories; the options were still accepted.
        send(env, SET_CORE_OPTIONS_V2, &mut options);
        return;
    }
    if version == 1 {
        let mut raw_definitions: Vec<_> = definitions
            .iter()
            .map(|d| RawDefinitionV1 {
                key: d.key.as_ptr(),
                desc: d.label.as_ptr(),
                info: optional(d.description),
                values: raw_values(d),
                default_value: d.default.as_ptr(),
            })
            .collect();
        raw_definitions.push(RawDefinitionV1 {
            key: ptr::null(),
            desc: ptr::null(),
            info: ptr::null(),
            values: [NO_VALUE; MAX_VALUES],
            default_value: ptr::null(),
        });
        if unsafe { env(SET_CORE_OPTIONS, raw_definitions.as_mut_ptr().cast()) } {
            return;
        }
    }
    // The legacy frontend parses the default as the first value.
    let mut values = Vec::new();
    let mut vars = Vec::new();
    for def in definitions {
        if def.label.to_bytes().contains(&b';')
            || def
                .values
                .iter()
                .any(|v| v.value.to_bytes().contains(&b'|'))
        {
            continue;
        }
        let mut legacy = def.label.to_bytes().to_vec();
        legacy.extend_from_slice(b"; ");
        legacy.extend_from_slice(def.default.to_bytes());
        for v in def.values.iter().filter(|v| v.value != def.default) {
            legacy.push(b'|');
            legacy.extend_from_slice(v.value.to_bytes());
        }
        let legacy = CString::new(legacy).expect("CStr contains no interior NUL");
        vars.push(Variable {
            key: def.key.as_ptr(),
            value: legacy.as_ptr(),
        });
        values.push(legacy);
    }
    if !vars.is_empty() {
        vars.push(Variable {
            key: ptr::null(),
            value: ptr::null(),
        });
        unsafe { env(SET_VARIABLES, vars.as_mut_ptr().cast()) };
    }
}

#[derive(Default)]
pub(crate) struct OptionsState {
    values: HashMap<&'static CStr, &'static CStr>,
}

impl OptionsState {
    /// A forced refresh (before loading content) applies every declared value.
    /// Otherwise poll only the update flag, then return only changed options.
    pub(crate) fn sync(
        &mut self,
        env: Environment,
        definitions: &[OptionDefinition],
        force: bool,
    ) -> Vec<(&'static CStr, &'static CStr)> {
        let mut changed = Vec::new();
        let mut updated = false;
        if definitions.is_empty()
            || (!force && (!send(env, GET_VARIABLE_UPDATE, &mut updated) || !updated))
        {
            return changed;
        }
        for def in valid_definitions(definitions) {
            let mut variable = Variable {
                key: def.key.as_ptr(),
                value: ptr::null(),
            };
            let current = if send(env, GET_VARIABLE, &mut variable) && !variable.value.is_null() {
                // This string belongs to the frontend and is used only before
                // the next callback; retain the matching core-owned choice.
                let host_value = unsafe { CStr::from_ptr(variable.value) };
                def.values
                    .iter()
                    .find(|v| v.value == host_value)
                    .map_or(def.default, |v| v.value)
            } else {
                def.default
            };
            let prior = self.values.insert(def.key, current);
            if force || prior != Some(current) {
                changed.push((def.key, current));
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    static CATEGORIES: &[OptionCategory] = &[OptionCategory {
        key: c"video",
        label: c"Video",
        description: None,
    }];
    static VALUES: &[OptionValue] = &[
        OptionValue {
            value: c"small",
            label: Some(c"Small"),
        },
        OptionValue {
            value: c"large",
            label: Some(c"Large"),
        },
    ];
    static DEFS: &[OptionDefinition] = &[OptionDefinition {
        key: c"fixture_scale",
        label: c"Scale",
        description: Some(c"Size of the image"),
        category: Some(c"video"),
        values: VALUES,
        default: c"large",
    }];

    #[derive(Default)]
    struct Host {
        version: Option<u32>,
        v1_supported: bool,
        commands: Vec<u32>,
        payload: Vec<String>,
        value: Option<&'static CStr>,
        update: Option<bool>,
    }

    thread_local! {
        static HOST: RefCell<Host> = RefCell::new(Host::default());
    }

    fn with_host<T>(f: impl FnOnce(&mut Host) -> T) -> T {
        HOST.with(|host| f(&mut host.borrow_mut()))
    }

    fn observe(host: &mut Host, ptrs: &[*const c_char]) {
        host.payload = ptrs
            .iter()
            .map(|&ptr| {
                if ptr.is_null() {
                    String::from("<NULL>")
                } else {
                    unsafe { CStr::from_ptr(ptr) }
                        .to_string_lossy()
                        .into_owned()
                }
            })
            .collect();
    }

    unsafe extern "C" fn host(cmd: u32, data: *mut c_void) -> bool {
        with_host(|host| {
            host.commands.push(cmd);
            match cmd {
                GET_CORE_OPTIONS_VERSION => {
                    if let Some(version) = host.version {
                        unsafe { data.cast::<u32>().write(version) };
                        true
                    } else {
                        false
                    }
                }
                SET_CORE_OPTIONS_V2 => {
                    let p = unsafe { &*data.cast::<RawOptionsV2>() };
                    let c = unsafe { &*p.categories };
                    let d = unsafe { &*p.definitions };
                    observe(
                        host,
                        &[
                            c.key,
                            c.desc,
                            unsafe { (*p.categories.add(1)).key },
                            d.key,
                            d.desc,
                            d.info,
                            d.category_key,
                            d.values[0].value,
                            d.values[1].label,
                            d.values[2].value,
                            d.default_value,
                            unsafe { (*p.definitions.add(1)).key },
                        ],
                    );
                    false // no category UI; this must NOT trigger another registration
                }
                SET_CORE_OPTIONS => {
                    let p = data.cast::<RawDefinitionV1>();
                    let d = unsafe { &*p };
                    observe(
                        host,
                        &[d.key, d.values[0].value, d.default_value, unsafe {
                            (*p.add(1)).key
                        }],
                    );
                    host.v1_supported
                }
                SET_VARIABLES => {
                    let p = data.cast::<Variable>();
                    let v = unsafe { &*p };
                    observe(host, &[v.key, v.value, unsafe { (*p.add(1)).key }]);
                    true
                }
                GET_VARIABLE_UPDATE => {
                    if let Some(update) = host.update.take() {
                        unsafe { data.cast::<bool>().write(update) };
                        true
                    } else {
                        false
                    }
                }
                GET_VARIABLE => {
                    unsafe { (*data.cast::<Variable>()).value = optional(host.value) };
                    true
                }
                _ => false,
            }
        })
    }

    #[test]
    fn v2_false_does_not_reregister_options() {
        with_host(|h| h.version = Some(2));
        register(host, CATEGORIES, DEFS);
        with_host(|h| {
            assert_eq!(h.commands, [GET_CORE_OPTIONS_VERSION, SET_CORE_OPTIONS_V2]);
            assert_eq!(
                h.payload,
                [
                    "video",
                    "Video",
                    "<NULL>",
                    "fixture_scale",
                    "Scale",
                    "Size of the image",
                    "video",
                    "small",
                    "Large",
                    "<NULL>",
                    "large",
                    "<NULL>",
                ]
            );
        });
    }

    #[test]
    fn v1_and_legacy_payloads_keep_the_declared_default() {
        with_host(|h| {
            h.version = Some(1);
            h.v1_supported = true;
        });
        register(host, CATEGORIES, DEFS);
        with_host(|h| {
            assert_eq!(h.commands, [GET_CORE_OPTIONS_VERSION, SET_CORE_OPTIONS]);
            assert_eq!(h.payload, ["fixture_scale", "small", "large", "<NULL>"]);
            *h = Host::default();
        });
        register(host, CATEGORIES, DEFS);
        with_host(|h| {
            assert_eq!(h.commands, [GET_CORE_OPTIONS_VERSION, SET_VARIABLES]);
            assert_eq!(h.payload, ["fixture_scale", "Scale; large|small", "<NULL>"]);
        });
    }

    #[test]
    fn only_declared_values_are_delivered_and_unchanged_values_are_not_reapplied() {
        let mut options = OptionsState::default();
        with_host(|h| h.value = Some(c"small"));
        assert_eq!(
            options.sync(host, DEFS, true),
            [(c"fixture_scale", c"small")]
        );
        with_host(|h| {
            h.commands.clear();
            h.update = Some(false);
        });
        assert!(options.sync(host, DEFS, false).is_empty());
        with_host(|h| {
            assert_eq!(h.commands, [GET_VARIABLE_UPDATE]);
            h.update = Some(true);
        });
        assert!(options.sync(host, DEFS, false).is_empty());
        with_host(|h| {
            h.update = Some(true);
            h.value = Some(c"invalid");
        });
        assert_eq!(
            options.sync(host, DEFS, false),
            [(c"fixture_scale", c"large")]
        );
        assert!(options.sync(host, DEFS, false).is_empty());
        assert_eq!(
            options.sync(host, DEFS, true),
            [(c"fixture_scale", c"large")]
        );
    }

    #[test]
    fn invalid_or_empty_definitions_publish_nothing() {
        let bad = OptionDefinition {
            default: c"invalid",
            ..DEFS[0]
        };
        register(host, CATEGORIES, &[bad]);
        register(host, &[], &[]);
        assert!(OptionsState::default().sync(host, &[], true).is_empty());
        with_host(|h| assert!(h.commands.is_empty()));
    }
}
