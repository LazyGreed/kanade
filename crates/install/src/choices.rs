//! The plan's choices, and how one key changes them.

/// shell-only, niri, sddm, then the login screen row only while sddm is on, then optional packages.
pub fn choice_count(sddm: bool) -> usize {
    if sddm { 5 } else { 4 }
}

pub fn niri_on(shell_only: bool, no_niri: bool, sddm: bool, requested: bool) -> bool {
    sddm || requested || (!shell_only && !no_niri)
}

pub fn toggle(
    focus: usize,
    shell_only: &mut bool,
    niri: &mut bool,
    sddm: &mut bool,
    login_niri: &mut bool,
    optional: &mut bool,
) {
    let optional_at = if *sddm { 4 } else { 3 };
    match focus {
        0 => {
            *shell_only = !*shell_only;
            if *shell_only {
                *niri = false;
                *sddm = false;
            }
        }
        1 => {
            *niri = !*niri;
            if !*niri {
                *sddm = false;
            }
        }
        2 => {
            *sddm = !*sddm;
            if *sddm {
                *niri = true;
            }
        }
        3 if *sddm => *login_niri = !*login_niri,
        at if at == optional_at => *optional = !*optional,
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::{choice_count, niri_on, toggle};

    #[test]
    fn choices_follow_the_rules() {
        let mut shell_only = false;
        let mut niri = true;
        let mut sddm = false;
        let mut login_niri = false;
        let mut optional = false;

        toggle(
            0,
            &mut shell_only,
            &mut niri,
            &mut sddm,
            &mut login_niri,
            &mut optional,
        );
        assert!(shell_only && !niri && !sddm);

        toggle(
            1,
            &mut shell_only,
            &mut niri,
            &mut sddm,
            &mut login_niri,
            &mut optional,
        );
        assert!(shell_only && niri && !sddm);

        toggle(
            2,
            &mut shell_only,
            &mut niri,
            &mut sddm,
            &mut login_niri,
            &mut optional,
        );
        assert!(shell_only && niri && sddm);
        assert_eq!(choice_count(sddm), 5);

        toggle(
            3,
            &mut shell_only,
            &mut niri,
            &mut sddm,
            &mut login_niri,
            &mut optional,
        );
        assert!(login_niri);
        toggle(
            4,
            &mut shell_only,
            &mut niri,
            &mut sddm,
            &mut login_niri,
            &mut optional,
        );
        assert!(optional);

        toggle(
            1,
            &mut shell_only,
            &mut niri,
            &mut sddm,
            &mut login_niri,
            &mut optional,
        );
        assert!(!niri && !sddm && optional);
        assert_eq!(choice_count(sddm), 4);

        assert!(niri_on(false, false, false, false));
        assert!(!niri_on(true, false, false, false));
        assert!(niri_on(true, true, true, false));
        assert!(niri_on(true, true, false, true));
        assert!(!niri_on(false, true, false, false));
    }
}
