//! Couplings that are valid in pairs but impossible together. Such coils
//! deliver energy without limit, so a run gives any voltage.
use super::{Card, Problems};
use crate::{
    netlist::{
        fault::{Fault, Place},
        ComponentKind, ComponentPayload, PreparedNetlist,
    },
    parser::NetlistParser,
    Result, SpicError,
};
use std::collections::{HashMap, HashSet, VecDeque};

/// A deck may give each coefficient with ten decimals, so `0.9999999999` can
/// stand for 1 and `0.7071067812` for the root of 0.5. The rounding of the
/// calculation is far smaller up to hundreds of coils.
const ROUNDING: f64 = 1e-10;

/// Limits the time to make a set smaller. No limit up to 256 coils: these need
/// two factorizations each, and one takes a sixth of the cube of the coils.
const WORK: usize = 1 << 33;

/// Names that a message lists.
const SHOWN: usize = 10;

struct Coupling<'a> {
    /// Position in the document.
    component: usize,
    name: &'a str,
    coils: [usize; 2],
    fields: [&'a str; 2],
}

/// The inductances divided by the roots of the self-inductances: ones on the
/// diagonal and the coefficients beside it. Coils exist if and only if this
/// matrix has no negative eigenvalue.
#[derive(Default)]
struct Coils<'a> {
    names: Vec<&'a str>,
    /// Coupled coils and coefficients of each coil.
    links: Vec<Vec<(usize, f64)>>,
}

/// Report one impossible set of each group of coupled coils.
pub(super) fn review(
    prepared: &PreparedNetlist,
    devices: &[(usize, Card<'_>)],
    problems: &mut Problems,
) -> Result<()> {
    // The assembly reports a card that is wrong by itself.
    let Some((coils, couplings)) = read(prepared) else {
        return Ok(());
    };
    for group in coils.groups() {
        let Some(set) = coils.impossible_set(group) else {
            continue;
        };
        let cards: Vec<_> = couplings
            .iter()
            .filter(|card| card.coils.iter().all(|coil| set.contains(coil)))
            .collect();
        // The last card completes the set.
        let Some(last) = cards.last() else { continue };
        let message = coils.message(&set, &cards);
        let found = devices.iter().map(|(_, card)| card).find_map(|card| {
            let fields = NetlistParser::split_line(card.text);
            let names = [last.name, last.fields[0], last.fields[1]];
            let is_last = card.scope.is_none()
                && fields.len() > names.len()
                && fields
                    .iter()
                    .zip(names)
                    .all(|(a, b)| a.eq_ignore_ascii_case(b));
            is_last.then(|| card.field_error(fields[names.len()], &message))
        });
        problems.add(found.unwrap_or_else(|| {
            let fault = Fault::from(SpicError::Parse(message));
            prepared.locate(fault.at(|| Some(Place::Component(last.component))))
        }))?;
    }
    Ok(())
}

/// The coils and K cards of a deck, unless a card is wrong by itself.
fn read(prepared: &PreparedNetlist) -> Option<(Coils<'_>, Vec<Coupling<'_>>)> {
    let components = &prepared.document().components;
    let mut coils = Coils::default();
    let mut indices = HashMap::new();
    for component in components {
        if component.kind == ComponentKind::Inductor {
            indices.insert(component.name.to_ascii_lowercase(), coils.names.len());
            coils.names.push(&component.name);
            coils.links.push(Vec::new());
        }
    }
    let mut pairs = HashSet::new();
    let mut couplings = Vec::new();
    for (position, component) in components.iter().enumerate() {
        let ComponentPayload::MutualInductor {
            primary,
            secondary,
            coupling,
        } = &component.payload
        else {
            continue;
        };
        let index = |name: &str| indices.get(&name.to_ascii_lowercase()).copied();
        let (a, b) = (index(primary)?, index(secondary)?);
        if a == b || !pairs.insert((a.min(b), a.max(b))) {
            return None;
        }
        coils.links[a].push((b, *coupling));
        coils.links[b].push((a, *coupling));
        couplings.push(Coupling {
            component: position,
            name: &component.name,
            coils: [a, b],
            fields: [primary, secondary],
        });
    }
    Some((coils, couplings))
}

impl Coils<'_> {
    /// Coils that are coupled, directly or through others. Each coil is near
    /// those that it is coupled to, and behind most of them.
    fn groups(&self) -> Vec<Vec<usize>> {
        let mut seen = vec![false; self.links.len()];
        let mut groups = Vec::new();
        for first in 0..self.links.len() {
            if std::mem::replace(&mut seen[first], true) {
                continue;
            }
            let mut group = Vec::new();
            let mut queue = VecDeque::from([first]);
            while let Some(coil) = queue.pop_front() {
                group.push(coil);
                for &(other, _) in &self.links[coil] {
                    if !std::mem::replace(&mut seen[other], true) {
                        queue.push_back(other);
                    }
                }
            }
            group.reverse();
            groups.push(group);
        }
        groups
    }

    /// A small set of coils of the group with impossible couplings.
    fn impossible_set(&self, group: Vec<usize>) -> Option<Vec<usize>> {
        // Errors of the coefficients change no eigenvalue by more than their
        // largest sum in a row.
        let links = group.iter().map(|&coil| self.links[coil].len()).max()?;
        let diagonal = 1. + ROUNDING * links as f64;
        let mut set = group;
        let last = self.failure(&set, diagonal)?;
        if let Some(three) = self.impossible_three(&set, diagonal) {
            return Some(three.into());
        }
        set.truncate(last + 1);
        // Leave out parts that are not needed, down to single coils. The other
        // coils keep their order, so this never takes longer than before.
        let mut passes = (WORK / set.len().saturating_pow(3)).max(64);
        let mut size = set.len() / 2;
        while size > 0 {
            let mut start = 0;
            while start < set.len() && passes > 0 {
                let end = set.len().min(start + size);
                let mut rest = [&set[..start], &set[end..]].concat();
                match self.failure(&rest, diagonal) {
                    Some(last) => {
                        rest.truncate(last + 1);
                        set = rest;
                    }
                    None => start = end,
                }
                passes -= 1;
            }
            size /= 2;
        }
        Some(set)
    }

    /// Cholesky factorization in the given order. Return the position of the
    /// first coil that is impossible with those before it.
    fn failure(&self, order: &[usize], diagonal: f64) -> Option<usize> {
        let positions: HashMap<_, _> = order
            .iter()
            .enumerate()
            .map(|(at, coil)| (coil, at))
            .collect();
        // Each row starts at its first coupling. The entries before it stay zero.
        let mut rows: Vec<(usize, Vec<f64>)> = Vec::with_capacity(order.len());
        for (at, &coil) in order.iter().enumerate() {
            let links = self.links[coil].iter();
            let earlier: Vec<_> = links
                .filter_map(|(other, k)| Some((*positions.get(other)?, *k)))
                .filter(|(position, _)| *position < at)
                .collect();
            let first = earlier.iter().map(|(position, _)| *position).min();
            let first = first.unwrap_or(at);
            let mut row = vec![0.; at - first + 1];
            for (position, k) in earlier {
                row[position - first] = k;
            }
            let mut rest = diagonal;
            for column in first..at {
                let (start, other) = &rows[column];
                let common = first.max(*start);
                let own = &row[common - first..column - first];
                let sum: f64 = own
                    .iter()
                    .zip(&other[common - start..])
                    .map(|(a, b)| a * b)
                    .sum();
                let value = (row[column - first] - sum) / other[column - start];
                row[column - first] = value;
                rest -= value * value;
            }
            if rest <= 0. {
                return Some(at);
            }
            row[at - first] = rest.sqrt();
            rows.push((first, row));
        }
        None
    }

    /// Most mistakes are in the couplings of three coils. Find the first three
    /// that are impossible together, also if one pair has no coupling.
    fn impossible_three(&self, group: &[usize], diagonal: f64) -> Option<[usize; 3]> {
        let mut third = vec![0.; self.links.len()];
        // In the order of the deck.
        let mut centres = group.to_vec();
        centres.sort_unstable();
        for centre in centres {
            let links = &self.links[centre];
            for &(a, ka) in links {
                self.links[a].iter().for_each(|&(coil, k)| third[coil] = k);
                let found = links.iter().find(|&&(b, kb)| {
                    let (p, q) = (diagonal - ka * ka / diagonal, diagonal - kb * kb / diagonal);
                    let r = third[b] - ka * kb / diagonal;
                    a < b && p * q < r * r
                });
                if let Some(&(b, _)) = found {
                    return Some([centre, a, b]);
                }
                self.links[a].iter().for_each(|&(coil, _)| third[coil] = 0.);
            }
        }
        None
    }

    fn message(&self, set: &[usize], cards: &[&Coupling<'_>]) -> String {
        let mut coils = set.to_vec();
        coils.sort_unstable();
        let names: Vec<_> = coils.iter().map(|&coil| self.names[coil]).collect();
        let cards: Vec<_> = cards.iter().map(|card| card.name).collect();
        let mut message = format!(
            "the couplings {} of the coils {} are impossible together",
            list(&cards),
            list(&names)
        );
        let is_missing =
            |&(a, b): &(usize, usize)| self.links[a].iter().all(|(coil, _)| *coil != b);
        let pairs = coils
            .iter()
            .enumerate()
            .flat_map(|(i, &a)| coils[i + 1..].iter().map(move |&b| (a, b)));
        let missing: Vec<_> = pairs.filter(is_missing).collect();
        match missing[..] {
            [] => {}
            [(a, b)] => message.push_str(&format!(
                ", '{}' and '{}' have no K card, which means 0",
                self.names[a], self.names[b]
            )),
            _ => message.push_str(&format!(
                ", {} pairs of these coils have no K card, which means 0",
                missing.len()
            )),
        }
        message
    }
}

fn list(names: &[&str]) -> String {
    let mut shown: Vec<_> = names
        .iter()
        .take(SHOWN)
        .map(|name| format!("'{name}'"))
        .collect();
    let last = match names.len() {
        0..=SHOWN => shown.pop().unwrap_or_default(),
        all => format!("{} more", all - SHOWN),
    };
    if shown.is_empty() {
        return last;
    }
    format!("{} and {last}", shown.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nalgebra::{DMatrix, SymmetricEigen};

    fn coils(k: &DMatrix<f64>) -> Coils<'static> {
        let others = |coil| (0..k.nrows()).filter(move |&other| other != coil);
        let links = |coil| others(coil).map(move |other| (other, k[(coil, other)]));
        Coils {
            names: vec!["L"; k.nrows()],
            links: (0..k.nrows()).map(|coil| links(coil).collect()).collect(),
        }
    }

    fn least_eigenvalue(k: &DMatrix<f64>) -> f64 {
        SymmetricEigen::new(k.clone()).eigenvalues.min()
    }

    fn all(k: &DMatrix<f64>) -> Vec<usize> {
        (0..k.nrows()).collect()
    }

    /// Numbers between -1 and 1 that are the same in each run.
    fn numbers(seed: u64) -> impl FnMut() -> f64 {
        let mut state = seed;
        move || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 11) as f64 / (1u64 << 52) as f64 - 1.
        }
    }

    #[test]
    fn the_limit_is_ten_decimals_below_a_zero_eigenvalue() {
        let mut next = numbers(1);
        for size in [3, 4, 7, 20, 60] {
            for _ in 0..20 {
                let mut pairs = DMatrix::zeros(size, size);
                for a in 0..size {
                    for b in 0..a {
                        pairs[(a, b)] = next();
                        pairs[(b, a)] = pairs[(a, b)];
                    }
                }
                let least = least_eigenvalue(&pairs);
                let slack = ROUNDING * (size - 1) as f64;
                for (eigenvalue, is_possible) in
                    [(0., true), (-0.9 * slack, true), (-1.1 * slack, false)]
                {
                    // The least eigenvalue is now 1 + scale * least.
                    let scale = (eigenvalue - 1.) / least;
                    let mut k = &pairs * scale;
                    k.fill_diagonal(1.);
                    let found = coils(&k).impossible_set(all(&k));
                    assert_eq!(found.is_none(), is_possible, "{size} {eigenvalue}");
                }
            }
        }
    }

    #[test]
    fn a_set_is_impossible_and_needs_each_of_its_coils() {
        let mut next = numbers(2);
        let mut sizes = HashSet::new();
        for case in 0..300 {
            let size = 4 + case % 12;
            // Coils near each other in a random space, then one wrong value or
            // too much coupling of all.
            let vectors = DMatrix::from_fn(size, size, |_, _| next());
            let mut k = &vectors * vectors.transpose();
            let roots: Vec<_> = (0..size).map(|coil| k[(coil, coil)].sqrt()).collect();
            k = DMatrix::from_fn(size, size, |a, b| k[(a, b)] / (roots[a] * roots[b]));
            if case % 2 == 0 {
                k[(1, 3)] = -k[(1, 3)];
                k[(3, 1)] = k[(1, 3)];
            } else {
                k *= 1.4;
            }
            k.fill_diagonal(1.);
            if k.iter().any(|k| k.abs() > 1.) {
                continue;
            }
            let Some(set) = coils(&k).impossible_set(all(&k)) else {
                assert!(least_eigenvalue(&k) > -1e-8);
                continue;
            };
            assert!(least_eigenvalue(&k.select_rows(&set).select_columns(&set)) < 0.);
            for left_out in &set {
                let rest: Vec<_> = set
                    .iter()
                    .copied()
                    .filter(|coil| coil != left_out)
                    .collect();
                assert!(
                    least_eigenvalue(&k.select_rows(&rest).select_columns(&rest)) > -1e-8,
                    "{left_out} is not needed in {set:?}\n{k}"
                );
            }
            sizes.insert(set.len());
        }
        assert!(sizes.len() > 4, "{sizes:?}");
    }

    /// With the couplings -1/(n - 1) of n coils all are needed.
    #[test]
    fn hundreds_of_coils_are_fast_on_both_sides_of_the_limit() {
        let size = 300;
        for (excess, is_possible) in [(-1e-6, true), (1e-6, false)] {
            let value = -(1. + excess) / (size - 1) as f64;
            let mut k = DMatrix::from_element(size, size, value);
            k.fill_diagonal(1.);
            let coils = coils(&k);
            assert_eq!(coils.failure(&all(&k), 1.).is_none(), is_possible);
        }
    }
}
