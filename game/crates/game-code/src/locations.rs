//! The named locations of a game's package (docs/dev/reference/hooks.md, "Named locations").

/// Makes a package's `Location` from `<identifier> = "<name>",` lines, which the lift reads too: one a line, in its
/// `src/locations.rs`. Where each is, is in its `sites.toml`'s `[[location]]` tables. A build that names none has 0, and what
/// needs it is off there.
#[cfg_attr(not(test), allow(unused_macros, reason = "for a package that names locations; the one here has its own"))]
macro_rules! locations {
    ($($id:ident = $name:literal,)*) => {
        /// A named location.
        #[allow(non_camel_case_types)]
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Location { $($id),* }

        impl Location {
            /// Every one, in the order of its number.
            pub const ALL: &[Location] = &[$(Location::$id),*];

            /// Its name in the site table.
            #[must_use]
            pub const fn name(self) -> &'static str {
                match self { $(Location::$id => $name),* }
            }

            /// Its guest address in this build; 0: not named there.
            #[must_use]
            pub fn addr(self) -> u64 {
                static AT: std::sync::OnceLock<Vec<u64>> = std::sync::OnceLock::new();
                let at = AT.get_or_init(|| {
                    let named = host_sys::locations::resolved();
                    let find = |l: &Location| named.iter().find(|(name, _)| name == l.name()).map_or(0, |(_, at)| *at);
                    Location::ALL.iter().map(find).collect()
                });
                at[self as usize]
            }

            /// It as a function of the game's.
            #[must_use]
            #[allow(dead_code, reason = "a package may name data alone")]
            pub fn func(self) -> guest::GameFn {
                guest::GameFn(self.addr())
            }
        }
    };
}

#[cfg(test)]
mod tests {
    locations! {
        race_state = "race.state",
        race_start = "race.start",
    }

    #[test]
    fn a_list_s_names_are_in_its_order() {
        let names: Vec<&str> = Location::ALL.iter().map(|l| l.name()).collect();
        assert_eq!(names, ["race.state", "race.start"]);
        assert_eq!(Location::ALL[Location::race_start as usize], Location::race_start);
    }
}
