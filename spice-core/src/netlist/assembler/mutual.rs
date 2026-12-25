use crate::{
    circuit::{elements::MutualInductor, Circuit},
    netlist::{ComponentKind, ComponentPayload, ComponentSpec},
    Result, SpicError,
};
use std::collections::{HashMap, HashSet};

/// Index windings before adding devices so K cards can precede either L card.
/// Use the same case folding as branch registration in the real and AC solvers.
pub(super) struct Couplings {
    windings: HashMap<String, Option<f64>>,
    /// Inductor cards without a value or a node.
    incomplete: HashSet<String>,
    pairs: HashSet<(String, String)>,
}

impl Couplings {
    pub(super) fn new<'a>(
        components: impl Iterator<Item = (&'a ComponentSpec, &'a ComponentPayload)>,
    ) -> Self {
        let mut windings = HashMap::new();
        let mut incomplete = HashSet::new();
        for (component, payload) in components {
            if let (
                ComponentKind::Inductor,
                ComponentPayload::Passive { value }
                | ComponentPayload::InitializedPassive { value, .. },
            ) = (&component.kind, payload)
            {
                // Only report ambiguous declarations when a K card needs them.
                windings
                    .entry(component.name.to_ascii_lowercase())
                    .and_modify(|entry| *entry = None)
                    .or_insert(Some(*value));
            } else if component.kind == ComponentKind::Inductor {
                incomplete.insert(component.name.to_ascii_lowercase());
            }
        }
        Self {
            windings,
            incomplete,
            pairs: HashSet::new(),
        }
    }

    /// Whether the card of this coil is at fault, not the K card that names it.
    pub(super) fn is_incomplete(&self, coil: &str) -> bool {
        self.incomplete.contains(&coil.to_ascii_lowercase())
    }

    pub(super) fn add(
        &mut self,
        circuit: &mut Circuit,
        name: &str,
        primary: &str,
        secondary: &str,
        coupling: f64,
    ) -> Result<()> {
        let invalid =
            |reason: String| SpicError::Circuit(format!("mutual inductor '{name}': {reason}"));
        // A caller may have edited the parsed payload. Never rely on the
        // low-level constructor's clamp when deriving the actual mutual stamp.
        if !(-1.0..=1.0).contains(&coupling) {
            return Err(invalid(format!(
                "coupling {coupling} must be finite and between -1 and 1"
            )));
        }
        let winding = |coil: &str| {
            let key = coil.to_ascii_lowercase();
            match self.windings.get(&key) {
                Some(Some(value)) if value.is_finite() && *value > 0. => Ok((key, *value)),
                Some(Some(_)) => Err(invalid(format!(
                    "'{coil}' must have finite positive inductance"
                ))),
                Some(None) => Err(invalid(format!("duplicate inductor name '{coil}'"))),
                None => Err(invalid(format!("unknown inductor '{coil}'"))),
            }
        };
        let (a, l1) = winding(primary)?;
        let (b, l2) = winding(secondary)?;
        if a == b {
            return Err(invalid(format!("'{primary}' cannot couple to itself")));
        }
        let pair = if a < b { (a, b) } else { (b, a) };
        if !self.pairs.insert(pair) {
            return Err(invalid(format!(
                "duplicate coupling between '{primary}' and '{secondary}'"
            )));
        }

        let mutual = MutualInductor::pair_value(l1, l2, coupling)
            .ok_or_else(|| invalid("unrepresentable mutual inductance".into()))?;
        circuit.add_element(Box::new(
            MutualInductor::new(name, primary, secondary, coupling).with_mutual_inductance(mutual),
        ));
        Ok(())
    }
}
