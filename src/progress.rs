//! Typed progress shared by the worker threads and the GUI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Preparing,
    Discovering,
    LoadingAi,
    Analyzing,
    SavingCatalog,
    LoadingLibrary,
    IndexingLibrary,
    CheckingModels,
    Connecting,
    Downloading,
    VerifyingModel,
    Copying,
    Moving,
    Undoing,
    Finalizing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit { None, Files, Bytes }

#[derive(Debug, Clone)]
pub struct ModelProgress {
    pub index: usize,
    pub count: usize,
    pub done: u64,
    pub total: Option<u64>,
    /// Network bytes transferred in this invocation, excluding cached models.
    pub transferred: u64,
    /// Measured average byte rate for the current transfer, not disk verification.
    pub bytes_per_second: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct Progress {
    pub stage: Stage,
    pub unit: Unit,
    pub done: u64,
    pub total: Option<u64>,
    pub detail: String,
    pub model: Option<ModelProgress>,
}

impl Progress {
    pub fn unknown(stage: Stage, detail: impl Into<String>) -> Self {
        Self { stage, unit: Unit::None, done: 0, total: None, detail: detail.into(), model: None }
    }
    pub fn files(stage: Stage, done: usize, total: Option<usize>, detail: impl Into<String>) -> Self {
        Self { stage, unit: Unit::Files, done: done as u64, total: total.map(|n|n as u64), detail: detail.into(), model: None }
    }
    pub fn model(stage: Stage, done: u64, total: Option<u64>, detail: impl Into<String>, model: ModelProgress) -> Self {
        Self { stage, unit: Unit::Bytes, done, total, detail: detail.into(), model: Some(model) }
    }
    pub fn fraction(&self) -> Option<f32> { fraction(self.done, self.total) }
}

pub fn fraction(done: u64, total: Option<u64>) -> Option<f32> {
    total.filter(|&n|n>0).map(|n|(done as f64 / n as f64).clamp(0.0, 1.0) as f32)
}

pub fn eta_seconds(done: u64, total: Option<u64>, rate: f64) -> Option<u64> {
    if !rate.is_finite() || rate <= 0.0 { return None; }
    let remaining = total?.saturating_sub(done);
    let seconds = (remaining as f64 / rate).ceil();
    if !seconds.is_finite() || seconds > u64::MAX as f64 { None } else { Some(seconds as u64) }
}

/// Unknown or overflowing component sizes imply an unknown combined total.
pub fn sum_known(sizes: impl IntoIterator<Item=Option<u64>>) -> Option<u64> {
    sizes.into_iter().try_fold(0u64, |sum,size|sum.checked_add(size?))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn bounded_progress_and_unknown_total() {
        assert_eq!(fraction(10,Some(20)),Some(0.5));
        assert_eq!(fraction(21,Some(20)),Some(1.0));
        assert_eq!(fraction(0,Some(0)),None);
        assert_eq!(fraction(10,None),None);
    }
    #[test] fn rate_and_eta() {
        assert_eq!(eta_seconds(100,Some(400),100.0),Some(3));
        assert_eq!(eta_seconds(99,Some(100),10.0),Some(1));
        assert_eq!(eta_seconds(100,None,100.0),None);
        assert_eq!(eta_seconds(100,Some(400),0.0),None);
        assert_eq!(eta_seconds(100,Some(400),f64::NAN),None);
    }
    #[test] fn aggregate_size_is_never_guessed() {
        assert_eq!(sum_known([Some(100),Some(20),Some(80)]),Some(200));
        assert_eq!(sum_known([Some(100),None,Some(80)]),None);
        assert_eq!(sum_known([Some(u64::MAX),Some(1)]),None);
    }
}
