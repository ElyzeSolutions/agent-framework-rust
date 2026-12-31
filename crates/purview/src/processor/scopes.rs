//! Finds the scopes that are for a content.

use std::borrow::Cow;

use crate::model::{
    DlpActionInfo, ExecutionMode, PolicyLocation, PolicyScope, ProtectionScopeActivities,
};

/// What the scopes say about one content.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Applicable {
    /// At least one scope is for the content.
    pub(super) applies: bool,
    /// The service must look at the content before it goes on.
    pub(super) is_inline: bool,
    /// What must happen in each case.
    pub(super) actions: Vec<DlpActionInfo>,
}

pub(super) fn applicable(
    scopes: &[PolicyScope],
    activity: ProtectionScopeActivities,
    location: &PolicyLocation,
) -> Applicable {
    let mut found = Applicable::default();
    for scope in scopes {
        let mut locations = scope.locations.iter();
        let fits = scope.activities.contains(activity)
            && locations.any(|other| is_same_place(other, location));
        if fits {
            found.applies = true;
            // A mode that this version does not know counts as inline.
            found.is_inline |= scope.execution_mode != Some(ExecutionMode::EVALUATE_OFFLINE);
            found.actions.extend(scope.policy_actions.iter().cloned());
        }
    }
    found
}

/// Adds the actions that are not there yet.
pub(super) fn combine(actions: &mut Vec<DlpActionInfo>, more: Vec<DlpActionInfo>) {
    let all = std::mem::take(actions);
    for action in all.into_iter().chain(more) {
        if !actions.contains(&action) {
            actions.push(action);
        }
    }
}

/// `given` comes from the service. It can write the type with another start, for example with `#`.
fn is_same_place(given: &PolicyLocation, own: &PolicyLocation) -> bool {
    let kind = own.data_type.rsplit('.').next().unwrap_or_default();
    let kind = kind.to_lowercase();
    !kind.is_empty()
        && !own.value.is_empty()
        && given.data_type.to_lowercase().ends_with(&kind)
        && normal(&kind, &given.value) == normal(&kind, &own.value)
}

/// Capital letters do not matter in an id and in the name of a domain. In an address they matter, except in its scheme and its host.
fn normal<'a>(kind: &str, value: &'a str) -> Cow<'a, str> {
    if !kind.ends_with("url") {
        return value.to_lowercase().into();
    }
    let host_start = value.find("://").map_or(0, |end| end + 3);
    let (scheme, rest) = value.split_at(host_start);
    let place_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (place, tail) = rest.split_at(place_end);
    let (person, host) = place.split_at(place.rfind('@').map_or(0, |end| end + 1));
    let (scheme, host) = (scheme.to_lowercase(), host.to_lowercase());
    format!("{scheme}{person}{host}{tail}").into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_same(kind: &str, given: &str, own: &str) -> bool {
        let given = PolicyLocation::new(format!("#{kind}"), given);
        is_same_place(&given, &PolicyLocation::new(kind, own))
    }

    #[test]
    fn capital_letters_matter_only_where_they_change_the_place() {
        assert!(is_same(PolicyLocation::APPLICATION, "ABC-1", "abc-1"));
        assert!(is_same(
            PolicyLocation::DOMAIN,
            "Example.com",
            "example.COM"
        ));
        for (given, own, expected) in [
            ("HTTPS://Example.com/a", "https://example.COM/a", true),
            ("https://example.com/A", "https://example.com/a", false),
            ("https://example.com?A", "https://example.com?a", false),
            ("https://example.com#A", "https://example.com#a", false),
            ("https://Ada@example.com", "https://ada@example.com", false),
            ("https://ada@EXAMPLE.com", "https://ada@example.com", true),
            ("Example.com/a", "example.com/a", true),
        ] {
            assert_eq!(
                is_same(PolicyLocation::URL, given, own),
                expected,
                "{given} {own}"
            );
        }
    }

    #[test]
    fn a_place_without_a_type_or_a_value_is_no_place() {
        assert!(!is_same("", "a", "a"));
        assert!(!is_same(PolicyLocation::DOMAIN, "", ""));
    }
}
