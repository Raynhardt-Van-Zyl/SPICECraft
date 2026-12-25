//! Bounded source stepping for a numerically singular MOS channel tangent.
//! Use only the previous stage's device bias as the next Newton seed.

use super::{
    Circuit, CurrentSource, DCAnalysis, DVector, ElementState, MNAMatrix, Mosfet, Resistor,
    VoltageSource,
};
use crate::solver::mna::{balanced_terms, EquationSystem};
use std::any::Any;

enum Device<'a> {
    Voltage(&'a VoltageSource),
    Current(&'a CurrentSource),
    Resistance(&'a Resistor),
    Channel(&'a Mosfet),
}

struct Steps<'a> {
    circuit: &'a Circuit,
    devices: Vec<Device<'a>>,
}

impl<'a> Steps<'a> {
    fn eligible(circuit: &'a Circuit) -> Option<Self> {
        // Halving must preserve the entire source value, even for subnormals.
        let scalable = |v: f64| v.is_finite() && (v * 0.5) * 2.0 == v;
        let mut pinned = vec![false; circuit.node_count()];
        pinned[0] = true;
        let mut channels = Vec::new();
        let mut driven = false;
        let mut devices = Vec::with_capacity(circuit.elements().len());
        for element in circuit.elements() {
            // A custom stamp may expose a built-in device through as_any().
            let actual = element.as_ref() as &dyn Any;
            let device = if let Some(v) = actual.downcast_ref::<VoltageSource>() {
                let pin = match (v.node_p, v.node_n) {
                    (0, n) | (n, 0) => n,
                    _ => return None,
                };
                if !scalable(v.value) || *pinned.get(pin)? {
                    return None;
                }
                pinned[pin] = true;
                Device::Voltage(v)
            } else if let Some(i) = actual.downcast_ref::<CurrentSource>() {
                if !scalable(i.value) || i.node_p == i.node_n {
                    return None;
                }
                driven |= i.value != 0.0;
                Device::Current(i)
            } else if let Some(r) = actual.downcast_ref::<Resistor>() {
                if !r.dissipates() {
                    return None;
                }
                Device::Resistance(r)
            } else {
                let m = actual.downcast_ref::<Mosfet>()?;
                if !m.model.valid_temperature_model() || m.body_diodes().is_some() {
                    return None;
                }
                channels.push(m);
                Device::Channel(m)
            };
            if element.get_nodes().iter().any(|&n| n >= pinned.len()) {
                return None;
            }
            devices.push(device);
        }

        // Exclude feedback through the gate or bulk, and voltage-source loops.
        if !driven
            || channels.is_empty()
            || channels
                .iter()
                .any(|m| !pinned[m.node_g] || !pinned[m.node_b])
        {
            return None;
        }
        Some(Self { circuit, devices })
    }

    fn solve_at(
        &self,
        analysis: &DCAnalysis,
        scale: f64,
        initial: ElementState,
    ) -> Option<(DVector<f64>, ElementState)> {
        log::debug!("DC source stepping after singular tangent, drive fraction {scale}");
        let (nodes, state) = analysis
            .solve_bias(self.circuit, initial, |bias, _| {
                if scale == 1.0 {
                    return Ok(MNAMatrix::stamp_operating_point(self.circuit, bias));
                }
                // Only independent source stamps scale. The MOS equivalent current
                // and shunt conductances remain those of the normal bias solve.
                Ok(MNAMatrix::stamp_real(
                    self.circuit,
                    None,
                    Some(bias),
                    |id, element, eq| match self.devices[id] {
                        Device::Voltage(v) => v.stamp_value(eq, scale * v.value),
                        Device::Current(i) => i.stamp_value(eq, scale * i.value),
                        _ => element.stamp_operating_point(eq, bias, id),
                    },
                ))
            })
            .ok()?;
        self.verify(scale, &nodes, &state)?;
        Some((nodes, state))
    }

    // Newton verifies each linearization. Also check KCL at the actual
    // terminal voltages, independent of any tangent or conductance floors.
    fn verify(&self, scale: f64, nodes: &DVector<f64>, state: &ElementState) -> Option<()> {
        if nodes.len() + 1 != self.circuit.node_count() || !nodes.iter().all(|v| v.is_finite()) {
            return None;
        }
        let voltage = |node| DCAnalysis::node_voltage(nodes, node);
        let mut rows = vec![Vec::new(); self.circuit.node_count()];
        for (row, voltage) in rows.iter_mut().skip(1).zip(nodes) {
            row.push(EquationSystem::GMIN * voltage);
        }
        for device in &self.devices {
            let (p, n, current) = match *device {
                Device::Voltage(v) => {
                    if !balanced_terms(&[voltage(v.node_p), -voltage(v.node_n), -scale * v.value]) {
                        return None;
                    }
                    let i = state.branch_currents.get(&v.name.to_ascii_lowercase())?;
                    (v.node_p, v.node_n, *i)
                }
                Device::Current(i) => (i.node_p, i.node_n, scale * i.value),
                Device::Resistance(r) => {
                    let drop = voltage(r.node_p) - voltage(r.node_n);
                    (r.node_p, r.node_n, drop / r.effective_resistance())
                }
                Device::Channel(m) => {
                    let [vgs, vds, vbs] = [m.node_g, m.node_d, m.node_b]
                        .map(|node| voltage(node) - voltage(m.node_s));
                    let (ids, gm, gds) = m.ids(vgs, vds, vbs);
                    if ![vgs, vds, vbs, gm, gds].iter().all(|v| v.is_finite()) {
                        return None;
                    }
                    (m.node_d, m.node_s, ids)
                }
            };
            if !current.is_finite() {
                return None;
            }
            rows[p].push(current);
            rows[n].push(-current);
        }
        rows.iter()
            .skip(1)
            .all(|row| balanced_terms(row))
            .then_some(())
    }
}

pub(super) fn recover(
    analysis: &DCAnalysis,
    circuit: &Circuit,
) -> Option<(DVector<f64>, ElementState)> {
    // Never bypass a deliberately reduced budget. At most two additional
    // Newton runs of 200 iterations each, even if the caller requested more.
    let limit = DCAnalysis::new().newton.max_iterations;
    if analysis.newton.max_iterations < limit {
        return None;
    }
    let steps = Steps::eligible(circuit)?;
    let mut bounded = DCAnalysis {
        newton: analysis.newton,
    };
    bounded.newton.max_iterations = limit;
    let (_, seed) = steps.solve_at(&bounded, 0.5, ElementState::new())?;
    steps.solve_at(&bounded, 1.0, seed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_netlist;

    const FOLLOWER: &str = include_str!("../../../tests/common/mos_follower.cir");

    #[test]
    fn excludes_unverified_devices_feedback_and_inexact_scaling() {
        for deck in [
            "V1 in 0 2\nR1 in 0 1k\nI1 in 0 1m".into(),
            FOLLOWER.replace("IS=0", "IS=1p"),
            FOLLOWER.replace("drain gate source", "drain drain source"),
            FOLLOWER.replace("source 0 N", "source source N"),
            format!("{FOLLOWER}E1 out 0 gate 0 1\n"),
            format!("{FOLLOWER}B1 out 0 V=V(gate)\n"),
            format!("{FOLLOWER}R9 source 0 -1k\n"),
        ] {
            let circuit = parse_netlist(&deck).unwrap();
            assert!(Steps::eligible(&circuit).is_none(), "{deck}");
        }
        let circuit = parse_netlist(&format!("{FOLLOWER}R9 source 0 1k\n")).unwrap();
        assert!(Steps::eligible(&circuit).is_some());
        let mut circuit = parse_netlist(FOLLOWER).unwrap();
        circuit.elements_mut()[1].set_value(f64::from_bits(1));
        assert!(Steps::eligible(&circuit).is_none());
    }

    #[test]
    fn full_drive_check_rejects_half_drive_and_inconsistent_nodes_or_branches() {
        let circuit = parse_netlist(FOLLOWER).unwrap();
        let steps = Steps::eligible(&circuit).unwrap();
        let dc = DCAnalysis::new();
        let (half, seed) = steps.solve_at(&dc, 0.5, ElementState::new()).unwrap();
        assert!(steps.verify(1., &half, &seed).is_none());
        let (mut nodes, mut state) = steps.solve_at(&dc, 1., seed).unwrap();
        let vg = state.branch_currents.remove("vg").unwrap();
        assert!(steps.verify(1., &nodes, &state).is_none());
        state.branch_currents.insert("vg".into(), -vg);
        assert!(steps.verify(1., &nodes, &state).is_none());
        state.branch_currents.insert("vg".into(), vg);
        nodes[circuit.get_node_index("source").unwrap() - 1] += 1e-6;
        assert!(steps.verify(1., &nodes, &state).is_none());
    }
}
