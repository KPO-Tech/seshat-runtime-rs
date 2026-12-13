//! States that merge updates: a node returns what it changes, and the state says how that merges in.

/// A graph state that merges updates field by field.
///
/// ```
/// use seshat_agent_graph::{State, reduce};
///
/// #[derive(Clone, Default)]
/// struct Review {
///     draft: String,
///     notes: Vec<String>,
/// }
///
/// #[derive(Default)]
/// struct ReviewUpdate {
///     draft: Option<String>,
///     notes: Vec<String>,
/// }
///
/// impl State for Review {
///     type Update = ReviewUpdate;
///
///     fn apply(&mut self, update: ReviewUpdate) {
///         reduce::replace(&mut self.draft, update.draft);
///         reduce::append(&mut self.notes, update.notes);
///     }
/// }
///
/// let mut review = Review::default();
/// review.apply(ReviewUpdate { draft: Some("v1".into()), notes: vec!["shorter".into()] });
/// review.apply(ReviewUpdate { notes: vec!["clearer".into()], ..ReviewUpdate::default() });
/// assert_eq!(review.draft, "v1");
/// assert_eq!(review.notes, ["shorter", "clearer"]);
/// ```
pub trait State: Clone + Send + Sync + 'static {
    /// What a node returns: the changes it makes.
    type Update: Send + 'static;

    /// Merges `update` into the state.
    fn apply(&mut self, update: Self::Update);
}

/// The usual ways a field takes an update.
pub mod reduce {
    /// Sets `field` when the update carries a value; keeps it otherwise.
    pub fn replace<T>(field: &mut T, value: Option<T>) {
        if let Some(value) = value {
            *field = value;
        }
    }

    /// Adds `values` at the end of `field`: a list that only grows.
    pub fn append<T>(field: &mut Vec<T>, values: impl IntoIterator<Item = T>) {
        field.extend(values);
    }
}
