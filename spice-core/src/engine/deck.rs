//! Run every analysis of a deck. A request for one analysis stays in the
//! parent module.
use super::{AnalysisRequest, AnalysisSpec, RunOutput, SimulationSession};
use crate::{
    analysis::{measure::AnalysisKind, Measurement},
    Result, SpicError,
};
use std::{fmt, ops::ControlFlow};

/// One analysis of a deck with the `.MEAS` and `.FOUR` cards that read it.
///
/// It displays as `analysis 2 of 3 (.AC)`, which names it in messages.
#[derive(Debug, Clone)]
pub struct DeckAnalysis {
    number: usize,
    count: usize,
    cards: Vec<AnalysisSpec>,
}

impl DeckAnalysis {
    /// One-based position among the analyses of the deck.
    pub fn number(&self) -> usize {
        self.number
    }

    /// How many analyses the deck has.
    pub fn count(&self) -> usize {
        self.count
    }

    /// The directive that selects the analysis, such as `.TRAN`. A deck with
    /// a `.STEP` card is one `.STEP` analysis, a deck without any an `.OP`.
    pub fn directive(&self) -> &'static str {
        let is_step = |card: &&AnalysisSpec| matches!(card, AnalysisSpec::Step(_));
        let main = self.cards.iter().find(is_step).or_else(|| {
            let mut cards = self.cards.iter();
            cards.find(|card| !is_report(card))
        });
        main.map_or(".OP", directive)
    }

    /// The analysis card and its reports in the order of the deck.
    pub fn cards(&self) -> &[AnalysisSpec] {
        &self.cards
    }
}

impl fmt::Display for DeckAnalysis {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (number, count) = (self.number, self.count);
        write!(f, "analysis {number} of {count} ({})", self.directive())
    }
}

/// The outcome of one analysis in [`SimulationSession::run_all`].
#[derive(Debug)]
pub struct DeckRun {
    pub analysis: DeckAnalysis,
    pub result: Result<RunOutput>,
}

impl SimulationSession {
    /// List the analyses of the deck in the order of their cards.
    ///
    /// Each analysis takes every `.MEAS` card of its type and each `.TRAN`
    /// also the `.FOUR` card. A `.STEP` card and its `.OP` are one analysis,
    /// and so is a deck without an analysis card. If there are several
    /// analyses, a report that none of them can supply is an error.
    pub fn deck_analyses(&self) -> Result<Vec<DeckAnalysis>> {
        let count = self.analysis_count();
        let is_step = |card: &AnalysisSpec| matches!(card, AnalysisSpec::Step(_));
        if count <= 1 || self.analyses.iter().any(is_step) {
            return Ok(vec![DeckAnalysis {
                number: 1,
                count: 1,
                cards: self.analyses.clone(),
            }]);
        }
        self.validate_inferred_analysis()?;
        // The type of samples that a report reads and an analysis supplies.
        let mut kinds = Vec::with_capacity(self.analyses.len());
        for card in &self.analyses {
            kinds.push(match card {
                AnalysisSpec::Measure(line) => {
                    let measurement = Measurement::from_directive(line)?;
                    let kind = measurement.analysis_type;
                    self.require(kind, &format!(".MEAS '{}'", measurement.name))?;
                    Some(kind)
                }
                AnalysisSpec::Fourier(_) => {
                    self.require(AnalysisKind::Tran, ".FOUR")?;
                    Some(AnalysisKind::Tran)
                }
                _ => sampled_kind(card),
            });
        }
        let mut analyses = Vec::with_capacity(count);
        for (own, card) in self.analyses.iter().enumerate() {
            if is_report(card) {
                continue;
            }
            let cards = self.analyses.iter().enumerate().filter(|&(index, other)| {
                index == own || (is_report(other) && kinds[index] == kinds[own])
            });
            analyses.push(DeckAnalysis {
                number: analyses.len() + 1,
                count,
                cards: cards.map(|(_, card)| card.clone()).collect(),
            });
        }
        Ok(analyses)
    }

    /// The number of cards that are not reports.
    fn analysis_count(&self) -> usize {
        self.analyses.iter().filter(|card| !is_report(card)).count()
    }

    fn require(&self, kind: AnalysisKind, report: &str) -> Result<()> {
        let mut cards = self.analyses.iter();
        if cards.any(|card| sampled_kind(card) == Some(kind)) {
            return Ok(());
        }
        let name = match kind {
            AnalysisKind::Tran => ".TRAN",
            AnalysisKind::Ac => ".AC",
            AnalysisKind::Dc => ".DC",
        };
        Err(SpicError::Analysis(format!(
            "{report} needs {name} in the same deck"
        )))
    }

    /// Run every analysis of the deck and keep one result for each.
    ///
    /// The results have the order of the cards. Each equals the result of a
    /// deck with only that analysis and its reports. A failure stays with its
    /// analysis and the later ones still run. Use [`Self::visit_analyses`] to
    /// drop each result before the next analysis starts.
    ///
    /// ```
    /// use spice_core::engine::{RunOutput, SimulationSession};
    ///
    /// let mut session = SimulationSession::from_netlist(
    ///     "V1 in 0 DC 6 AC 1\nR1 in out 1k\nR2 out 0 2k\n.op\n.dc V9 0 1 1\n.ac lin 1 1k 1k"
    /// )?;
    /// let runs = session.run_all()?;
    /// assert!(matches!(runs[0].result, Ok(RunOutput::OperatingPoint { .. })));
    /// assert_eq!(runs[1].analysis.to_string(), "analysis 2 of 3 (.DC)");
    /// assert!(runs[1].result.is_err());
    /// assert!(matches!(runs[2].result, Ok(RunOutput::Ac { .. })));
    /// # Ok::<_, spice_core::SpicError>(())
    /// ```
    pub fn run_all(&mut self) -> Result<Vec<DeckRun>> {
        let mut runs = Vec::new();
        let _ = self.visit_analyses(|analysis, session| {
            runs.push(DeckRun {
                analysis: analysis.clone(),
                result: session.run(AnalysisRequest::Infer),
            });
            Ok(ControlFlow::Continue(()))
        })?;
        Ok(runs)
    }

    /// Call `visit` for each analysis of the deck in the order of the cards.
    ///
    /// During the call [`Self::analyses`] has only the cards of that analysis.
    /// So `run(AnalysisRequest::Infer)`, the exports and the probe writers do
    /// the same as for a deck with this analysis alone. A failed run is an
    /// error only if the callback returns it. An error or a break ends the
    /// visit. An edit through [`Self::circuit_mut`] stays for later analyses.
    pub fn visit_analyses(
        &mut self,
        mut visit: impl FnMut(&DeckAnalysis, &mut Self) -> Result<ControlFlow<()>>,
    ) -> Result<ControlFlow<()>> {
        let selected = self.deck_analyses()?;
        let deck = std::mem::take(&mut self.analyses);
        let mut flow = Ok(ControlFlow::Continue(()));
        for analysis in &selected {
            self.analyses.clone_from(&analysis.cards);
            flow = visit(analysis, self);
            if !matches!(flow, Ok(ControlFlow::Continue(()))) {
                break;
            }
        }
        self.analyses = deck;
        flow
    }

    /// Strict import accepts no card that a run would then ignore.
    pub(super) fn refuse_ignored_analyses(&self) -> Result<()> {
        let origin = self.prepared_origin.as_ref();
        if !origin.is_some_and(|origin| origin.netlist.is_strict()) {
            return Ok(());
        }
        let count = self.analysis_count();
        if count <= 1 {
            return Ok(());
        }
        Err(SpicError::Analysis(format!(
            "the deck has {count} analyses and this request runs one, use run_all"
        )))
    }
}

fn is_report(card: &AnalysisSpec) -> bool {
    matches!(card, AnalysisSpec::Measure(_) | AnalysisSpec::Fourier(_))
}

/// The type that a `.MEAS` card names to read the samples of an analysis.
fn sampled_kind(card: &AnalysisSpec) -> Option<AnalysisKind> {
    match directive(card) {
        ".TRAN" => Some(AnalysisKind::Tran),
        ".AC" => Some(AnalysisKind::Ac),
        ".DC" => Some(AnalysisKind::Dc),
        _ => None,
    }
}

fn directive(card: &AnalysisSpec) -> &'static str {
    use AnalysisSpec::*;
    match card {
        OperatingPoint => ".OP",
        DcSweep { .. } | NestedDcSweep { .. } => ".DC",
        AcSweep { .. } => ".AC",
        Transient { .. } | TransientWindow { .. } | TransientUic { .. } => ".TRAN",
        DifferentialTransfer { .. } | CurrentTransfer { .. } | TransferFunction { .. } => ".TF",
        Measure(_) => ".MEAS",
        Step(_) => ".STEP",
        Noise(_) | NoiseSweep(_) => ".NOISE",
        Fourier(_) => ".FOUR",
        Distortion(_) | DistortionSweep(_) => ".DISTO",
        Sensitivity(_) => ".SENS",
        PoleZero(_) => ".PZ",
    }
}
