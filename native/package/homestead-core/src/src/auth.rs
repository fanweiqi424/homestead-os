//! Direct component mutations remain owner-only. The broker can expose
//! selected reads to Pilot. A Pilot grant cannot turn into a root login.
use crate::{fail, Result};
#[derive(Clone, Copy, PartialEq)]
pub enum Caller {
    Local {
        real: u32,
        effective: u32,
    },
    #[allow(dead_code)]
    Pilot,
}
#[derive(Clone, Copy)]
pub enum Operation {
    Catalogue,
    Components,
    Profile,
    Configuration,
    Service,
    Recovery,
}

pub fn authorize(caller: Caller, _operation: Operation) -> Result<()> {
    match caller {
        Caller::Pilot => fail("pilot_authorization_unavailable"),
        Caller::Local {
            real: 0,
            effective: 0,
        } => Ok(()),
        _ => fail("owner_required"),
    }
}

pub fn mutation(operation: Operation) -> Result<()> {
    #[cfg(feature = "fixture")]
    let caller = Caller::Local {
        real: 0,
        effective: 0,
    }; // Fixture main rejects uid 0 and the real root.
    #[cfg(not(feature = "fixture"))]
    let caller = Caller::Local {
        real: unsafe { libc::getuid() },
        effective: unsafe { libc::geteuid() },
    };
    authorize(caller, operation)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_implicit_pilot_or_setuid_grant() {
        for action in [
            Operation::Components,
            Operation::Catalogue,
            Operation::Profile,
            Operation::Service,
            Operation::Configuration,
            Operation::Recovery,
        ] {
            assert!(authorize(Caller::Pilot, action).is_err());
            assert!(authorize(
                Caller::Local {
                    real: 1000,
                    effective: 0
                },
                action
            )
            .is_err());
            assert!(authorize(
                Caller::Local {
                    real: 0,
                    effective: 1000
                },
                action
            )
            .is_err());
            assert!(authorize(
                Caller::Local {
                    real: 0,
                    effective: 0
                },
                action
            )
            .is_ok());
        }
    }
}
