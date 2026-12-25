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

/// Allowed error of the least eigenvalue, times the root of the number of K
/// cards of a coil. The errors of coefficients with 15 decimals are below
/// 0.5e-15. In a large matrix they do not add up but grow with the root, to
/// 0.6e-15 times the root. The factorization of 1000 coils at the limit needs
/// 0.1e-15 times the root. With more, the run of a few coils can grow without
/// limit.
const ROUNDING: f64 = 1e-15;

/// Errors of coefficients that were rounded to two decimals.
const DECIMALS: f64 = 5e-3;

/// Limits the time of all checks of a deck to a few seconds. The unit is one
/// step of a sum, a few nanoseconds.
const WORK: usize = 1_000_000_000;

/// A row of the factorization also needs memory and the places of its coils.
const ROW: usize = 100;

/// Names that a message lists.
const SHOWN: usize = 10;

struct Coupling<'a> {
    /// Position in the document.
    component: usize,
    name: &'a str,
    fields: [&'a str; 2],
}

struct Link {
    /// The coil at the other end.
    coil: usize,
    k: f64,
    /// Position of the K card in the list of couplings.
    card: usize,
}

/// The inductances divided by the roots of the self-inductances: ones on the
/// diagonal and the coefficients beside it. Coils exist if and only if this
/// matrix has no negative eigenvalue.
#[derive(Default)]
struct Coils<'a> {
    names: Vec<&'a str>,
    /// The couplings of each coil, in the order of the coils.
    links: Vec<Vec<Link>>,
}

/// The work that is left.
struct Work(usize);

/// The work was not enough for an answer.
#[derive(Debug, PartialEq)]
struct Unfinished;

impl Work {
    fn spend(&mut self, amount: usize) -> std::result::Result<(), Unfinished> {
        self.0 = self.0.checked_sub(amount).ok_or(Unfinished)?;
        Ok(())
    }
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
    let (sets, unchecked) = coils.impossible_sets(WORK);
    if sets.is_empty() && unchecked.is_none() {
        return Ok(());
    }
    let key = |fields: [&str; 3]| fields.map(str::to_ascii_lowercase);
    let mut cards = HashMap::new();
    for (_, card) in devices.iter().filter(|(_, card)| card.scope.is_none()) {
        if let [name, a, b, k, ..] = NetlistParser::split_line(card.text)[..] {
            cards.entry(key([name, a, b])).or_insert((card, k));
        }
    }
    let mut report = |last: usize, message: String| {
        let last = &couplings[last];
        let [a, b] = last.fields;
        problems.add(match cards.get(&key([last.name, a, b])) {
            Some((card, k)) => card.field_error(k, message),
            None => {
                let fault = Fault::from(SpicError::Parse(message));
                prepared.locate(fault.at(|| Some(Place::Component(last.component))))
            }
        })
    };
    for set in &sets {
        let cards = coils.cards(set);
        // The last card completes the set.
        if let Some(&last) = cards.last() {
            report(last, coils.message(set, &cards, &couplings))?;
        }
    }
    if let Some(group) = unchecked {
        if let (Some(&last), Some(&first)) = (coils.cards(&group).last(), group.last()) {
            let message = format!(
                "the check for impossible couplings is not complete, the {} coupled coils with \
                 '{}' are too many and later ones are not checked",
                group.len(),
                coils.names[first]
            );
            report(last, message)?;
        }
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
            let (ComponentPayload::Passive { value }
            | ComponentPayload::InitializedPassive { value, .. }) = component.payload
            else {
                return None;
            };
            if value > 0. {
                indices.insert(component.name.to_ascii_lowercase(), coils.names.len());
                coils.names.push(&component.name);
                coils.links.push(Vec::new());
            }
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
        for (coil, other) in [(a, b), (b, a)] {
            coils.links[coil].push(Link {
                coil: other,
                k: *coupling,
                card: couplings.len(),
            });
        }
        couplings.push(Coupling {
            component: position,
            name: &component.name,
            fields: [primary, secondary],
        });
    }
    for links in &mut coils.links {
        links.sort_unstable_by_key(|link| link.coil);
    }
    Some((coils, couplings))
}

impl Coils<'_> {
    /// An impossible set of each group that has one, and the first group that
    /// was too much work.
    fn impossible_sets(&self, work: usize) -> (Vec<Vec<usize>>, Option<Vec<usize>>) {
        let mut sets = Vec::new();
        let mut work = Work(work);
        let weights = self.weights();
        for group in self.groups() {
            let is_weak = |&coil: &usize| self.pull(coil, &weights) <= weights[coil];
            if group.len() < 3 || group.iter().all(is_weak) {
                continue;
            }
            match self.impossible_set(&group, &mut work) {
                Ok(set) => sets.extend(set),
                Err(Unfinished) => return (sets, Some(group)),
            }
        }
        (sets, None)
    }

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
                for link in &self.links[coil] {
                    if !std::mem::replace(&mut seen[link.coil], true) {
                        queue.push_back(link.coil);
                    }
                }
            }
            group.reverse();
            groups.push(group);
        }
        groups
    }

    /// Positive weights of the coils. If no coil has a smaller weight than the
    /// pull of its couplings, the matrix has no negative eigenvalue, whatever
    /// the signs. This settles large groups with weak couplings in little time.
    fn weights(&self) -> Vec<f64> {
        let mut weights = vec![1.; self.links.len()];
        for _ in 0..40 {
            let coils = weights.iter().enumerate();
            weights = coils
                .map(|(coil, weight)| weight + self.pull(coil, &weights))
                .collect();
        }
        weights
    }

    fn pull(&self, coil: usize, weights: &[f64]) -> f64 {
        let links = self.links[coil].iter();
        links.map(|link| link.k.abs() * weights[link.coil]).sum()
    }

    /// The largest number of couplings of one coil.
    fn most_links(&self, set: &[usize]) -> f64 {
        let links = set.iter().map(|&coil| self.links[coil].len());
        links.max().unwrap_or_default() as f64
    }

    /// A small set of coils of the group with impossible couplings.
    fn impossible_set(
        &self,
        group: &[usize],
        work: &mut Work,
    ) -> std::result::Result<Option<Vec<usize>>, Unfinished> {
        let diagonal = 1. + ROUNDING * self.most_links(group).sqrt();
        let Some(last) = self.failure(group, diagonal, work)? else {
            return Ok(None);
        };
        // The set is known to be impossible. Keep work for the other groups.
        let mut spare = Work(work.0 / 2);
        let kept = work.0 - spare.0;
        let set = self.smaller_set(&group[..=last], group, diagonal, &mut spare);
        work.0 = kept + spare.0;
        Ok(Some(set))
    }

    fn smaller_set(
        &self,
        found: &[usize],
        group: &[usize],
        diagonal: f64,
        work: &mut Work,
    ) -> Vec<usize> {
        if let Ok(Some(three)) = self.impossible_three(group, diagonal, work) {
            return three.into();
        }
        // Leave out parts that are not needed, down to single coils. The other
        // coils keep their order, so this never takes longer than before.
        let mut set = found.to_vec();
        let mut size = set.len() / 2;
        while size > 0 {
            let mut start = 0;
            while start < set.len() {
                let end = set.len().min(start + size);
                let mut rest = [&set[..start], &set[end..]].concat();
                match self.failure(&rest, diagonal, work) {
                    Ok(Some(last)) => {
                        rest.truncate(last + 1);
                        set = rest;
                    }
                    Ok(None) => start = end,
                    Err(Unfinished) => return set,
                }
            }
            size /= 2;
        }
        set
    }

    /// Cholesky factorization in the given order. Return the position of the
    /// first coil that is impossible with those before it.
    fn failure(
        &self,
        order: &[usize],
        diagonal: f64,
        work: &mut Work,
    ) -> std::result::Result<Option<usize>, Unfinished> {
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
                .filter_map(|link| Some((*positions.get(&link.coil)?, link.k)))
                .filter(|(position, _)| *position < at)
                .collect();
            let first = earlier.iter().map(|(position, _)| *position).min();
            let first = first.unwrap_or(at);
            let width = at - first;
            work.spend(ROW + 10 * self.links[coil].len() + width * width / 2)?;
            let mut row = vec![0.; width + 1];
            for (position, k) in earlier {
                row[position - first] = k;
            }
            for column in first..at {
                let (start, other) = &rows[column];
                let common = first.max(*start);
                let own = &row[common - first..column - first];
                let rest = remainder(row[column - first], own, &other[common - start..]);
                row[column - first] = rest / other[column - start];
            }
            let rest = remainder(diagonal, &row[..width], &row[..width]);
            if rest <= 0. {
                return Ok(Some(at));
            }
            row[width] = rest.sqrt();
            rows.push((first, row));
        }
        Ok(None)
    }

    /// Most mistakes are in the couplings of three coils. Find the first three
    /// that are impossible together, also if one pair has no coupling.
    fn impossible_three(
        &self,
        group: &[usize],
        diagonal: f64,
        work: &mut Work,
    ) -> std::result::Result<Option<[usize; 3]>, Unfinished> {
        // The first coils of the deck are at the end of the group.
        for &centre in group.iter().rev() {
            let links = &self.links[centre];
            for a in links {
                let mut others = self.links[a.coil].iter().peekable();
                work.spend(ROW + 2 * (links.len() + others.len()))?;
                let found = links.iter().find(|b| {
                    while others.next_if(|other| other.coil < b.coil).is_some() {}
                    let other = others.peek().filter(|other| other.coil == b.coil);
                    let k = other.map_or(0., |other| other.k);
                    let p = diagonal - a.k * a.k / diagonal;
                    let q = diagonal - b.k * b.k / diagonal;
                    let r = k - a.k * b.k / diagonal;
                    a.coil < b.coil && p * q < r * r
                });
                if let Some(b) = found {
                    return Ok(Some([centre, a.coil, b.coil]));
                }
            }
        }
        Ok(None)
    }

    /// The K cards between the coils of a set, in the order of the deck.
    fn cards(&self, set: &[usize]) -> Vec<usize> {
        let coils: HashSet<_> = set.iter().collect();
        let links = set.iter().flat_map(|coil| &self.links[*coil]);
        let both = links.filter(|link| coils.contains(&link.coil));
        let mut cards: Vec<_> = both.map(|link| link.card).collect();
        cards.sort_unstable();
        cards.dedup();
        cards
    }

    fn message(&self, set: &[usize], cards: &[usize], couplings: &[Coupling<'_>]) -> String {
        let mut coils = set.to_vec();
        coils.sort_unstable();
        let names: Vec<_> = coils.iter().map(|&coil| self.names[coil]).collect();
        let card_names: Vec<_> = cards.iter().map(|&card| couplings[card].name).collect();
        let mut message = format!(
            "the couplings {} of the coils {} are impossible together",
            list(&card_names),
            list(&names)
        );
        let missing = names.len() * (names.len() - 1) / 2 - cards.len();
        if let [a, b, c] = coils[..] {
            message.push_str(&self.range([a, b, c], cards, couplings));
        } else if missing > 0 {
            message.push_str(&format!(
                ", {missing} pairs of these coils have no K card, which means 0"
            ));
        }
        let rounded = 1. + DECIMALS * self.most_links(set);
        if self.failure(set, rounded, &mut Work(WORK / 100)) == Ok(None) {
            message.push_str(
                ". A small change makes them possible, so write 16 decimals or an \
                 expression such as {sqrt(.5)}",
            );
        }
        message
    }

    /// The values that are possible for one coupling of three coils.
    fn range(&self, [a, b, c]: [usize; 3], cards: &[usize], couplings: &[Coupling<'_>]) -> String {
        let link = |a: usize, b: usize| self.links[a].iter().find(|link| link.coil == b);
        let last = cards.last().filter(|_| cards.len() == 3);
        // The last card, or the pair without one.
        let is_wrong =
            |&(a, b, _): &(usize, usize, usize)| link(a, b).map(|link| &link.card) == last;
        let Some((a, b, c)) = [(a, b, c), (a, c, b), (b, c, a)].into_iter().find(is_wrong) else {
            return String::new();
        };
        let [ka, kb] = [a, b].map(|coil| link(coil, c).map_or(0., |link| link.k));
        let middle = ka * kb;
        let reach = ((1. - ka) * (1. + ka) * (1. - kb) * (1. + kb)).sqrt();
        // Six decimals inside the range, but keep a limit such as 0.62.
        let least = ((middle - reach) * 1e6 - 1e-6).ceil() / 1e6;
        let most = ((middle + reach) * 1e6 + 1e-6).floor() / 1e6;
        let range = match least < most {
            true => format!("between {} and {}", least + 0., most + 0.),
            false => format!("{middle}"),
        };
        match last {
            Some(&last) => format!(
                ", with the others '{}' must be {range}",
                couplings[last].name
            ),
            None => format!(
                ", without a K card '{}' and '{}' have the coupling 0, but it must be {range}",
                self.names[a], self.names[b]
            ),
        }
    }
}

/// The start less the products, with the rounding errors of each step added at
/// the end. A plain sum loses so much that 500 coils on a common plane would
/// look impossible with a small allowed error.
fn remainder(start: f64, a: &[f64], b: &[f64]) -> f64 {
    // Two halves whose products are exact.
    let halves = |value: f64| {
        let scaled = 134_217_729. * value;
        let high = scaled - (scaled - value);
        (high, value - high)
    };
    let mut sum = start;
    let mut lost = 0.;
    for (a, b) in a.iter().zip(b) {
        let product = a * b;
        let ((a, a_low), (b, b_low)) = (halves(*a), halves(*b));
        lost -= ((a * b - product) + a * b_low + a_low * b) + a_low * b_low;
        let next = sum - product;
        let change = next - sum;
        lost += (sum - (next - change)) - (product + change);
        sum = next;
    }
    sum + lost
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

    const ENOUGH: usize = usize::MAX;

    fn coils(k: &DMatrix<f64>) -> Coils<'static> {
        let size = k.nrows();
        let link = |a: usize, b: usize| Link {
            coil: b,
            k: k[(a, b)],
            card: size * a.min(b) + a.max(b),
        };
        let others = |coil| (0..size).filter(move |&other| other != coil && k[(coil, other)] != 0.);
        Coils {
            names: vec!["L"; size],
            links: (0..size)
                .map(|a| others(a).map(|b| link(a, b)).collect())
                .collect(),
        }
    }

    fn impossible_set(k: &DMatrix<f64>) -> Option<Vec<usize>> {
        let group: Vec<_> = (0..k.nrows()).collect();
        coils(k).impossible_set(&group, &mut Work(ENOUGH)).unwrap()
    }

    fn least_eigenvalue(k: &DMatrix<f64>) -> f64 {
        SymmetricEigen::new(k.clone()).eigenvalues.min()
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
    fn the_limit_is_a_few_roundings_below_a_zero_eigenvalue() {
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
                let slack = ROUNDING * ((size - 1) as f64).sqrt();
                // The reference has rounding errors too.
                for (eigenvalue, is_possible) in
                    [(0., true), (-0.2 * slack, true), (-3. * slack, false)]
                {
                    // The least eigenvalue is now 1 + scale * least.
                    let scale = (eigenvalue - 1.) / least;
                    let mut k = &pairs * scale;
                    k.fill_diagonal(1.);
                    let found = impossible_set(&k);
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
            let Some(set) = impossible_set(&k) else {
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

    #[test]
    fn a_remainder_keeps_the_digits_that_a_sum_loses() {
        let small = 1. / (1u64 << 30) as f64;
        assert_eq!(remainder(1., &[1. + small], &[1. - small]), small * small);
        assert_eq!(remainder(1., &[1e16, -1e16, 0.5], &[1., 1., 1.]), 0.5);
    }

    /// Coils on a common plane or with one common flux are at the limit, with the
    /// largest errors of the factorization.
    #[test]
    fn hundreds_of_coils_at_the_limit_are_possible() {
        let size = 500;
        let mut next = numbers(3);
        for dimensions in [1, 2, 3, 20] {
            let vectors = DMatrix::from_fn(size, dimensions, |_, _| next());
            let unit = DMatrix::from_fn(size, dimensions, |row, column| {
                vectors[(row, column)] / vectors.row(row).norm()
            });
            let mut k = (&unit * unit.transpose()).map(|k| k.clamp(-1., 1.));
            k.fill_diagonal(1.);
            assert_eq!(impossible_set(&k), None, "{dimensions}");
        }
        // The same error in each coefficient.
        let excess = 1. + 5e-14;
        let mut k = DMatrix::from_element(size, size, -excess / (size - 1) as f64);
        k.fill_diagonal(1.);
        let order: Vec<_> = (0..size).collect();
        let limit = 1. + ROUNDING * ((size - 1) as f64).sqrt();
        let failure = coils(&k).failure(&order, limit, &mut Work(ENOUGH));
        assert_eq!(failure, Ok(Some(size - 1)));
    }

    /// The search for a small set in the first group takes half of the work that
    /// is left, so the second group is still checked.
    #[test]
    fn a_long_search_leaves_work_for_other_groups() {
        let mut k = DMatrix::identity(43, 43);
        for a in 0..40 {
            for b in (0..40).filter(|b| *b != a) {
                k[(a, b)] = -0.04;
            }
        }
        for (a, b) in [(40, 41), (41, 40), (41, 42), (42, 41)] {
            k[(a, b)] = 0.9;
        }
        let (sets, unchecked) = coils(&k).impossible_sets(60_000);
        assert_eq!((sets.len(), unchecked), (2, None));
    }

    /// Groups of three coils, and four coils with a tail that is not needed.
    #[test]
    fn a_check_without_enough_work_says_so() {
        let mut k = DMatrix::identity(19, 19);
        let mut couple = |a: usize, b: usize, value: f64| {
            k[(a, b)] = value;
            k[(b, a)] = value;
        };
        for first in [0, 3, 6] {
            couple(first, first + 1, 0.9);
            couple(first + 1, first + 2, 0.9);
        }
        for coil in 9..13 {
            for other in coil + 1..13 {
                couple(coil, other, -0.4);
            }
        }
        for coil in 12..18 {
            couple(coil, coil + 1, 0.1);
        }
        let coils = coils(&k);
        let (all, unchecked) = coils.impossible_sets(ENOUGH);
        assert_eq!((all.len(), all[3].len(), unchecked), (4, 4, None));
        let mut finished = Vec::new();
        for work in (0..40_000).step_by(100) {
            let (sets, unchecked) = coils.impossible_sets(work);
            // The groups are checked in order, and each set is impossible.
            assert_eq!(sets.len() + usize::from(unchecked.is_some()), {
                let is_first = |group: &Vec<usize>| group[group.len() - 1] / 3;
                unchecked
                    .as_ref()
                    .map_or(4, |group| is_first(group).min(3) + 1)
            });
            for set in &sets {
                let part = k.select_rows(set).select_columns(set);
                assert!(least_eigenvalue(&part) < 0.);
            }
            finished.push((sets.len(), sets.last().map_or(0, Vec::len)));
        }
        assert_eq!(finished[0].0, 0);
        assert_eq!(finished[finished.len() - 1], (4, 4));
        // With little work the last set still has coils that it does not need.
        assert!(finished
            .iter()
            .any(|&(sets, last)| sets == 4 && last > 4 && last < 10));
        assert!(finished.windows(2).all(|pair| pair[0].0 <= pair[1].0));
    }
}
