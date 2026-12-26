//! The names in an SBML cell model: its species, compartments and parameters, and what a study
//! may do with each. No math is part of it.
//!
//! The entries are in the order of the file. A number the file gives as NaN is none: SBML writes
//! it for a value that is not set.

/// The names in an SBML model.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct CellModel {
    /// The model's id, where it has one.
    pub id: Option<String>,
    /// Its species.
    pub species: Vec<Species>,
    /// Its compartments.
    pub compartments: Vec<Compartment>,
    /// Its parameters, without those of a single reaction's rate.
    pub parameters: Vec<Parameter>,
    /// The stoichiometries of its reactions that have an id, which the simulator's finite
    /// elements take as parameters.
    pub stoichiometries: Vec<Stoichiometry>,
    /// Whether it has an algebraic rule: one that names no variable, so that only its math says
    /// which value it sets.
    #[cfg_attr(feature = "serde", serde(default))]
    pub algebraic: bool,
}

/// A species of the model.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Species {
    /// Its id.
    pub id: String,
    /// Its name for people, where it has one.
    pub name: Option<String>,
    /// The units of its concentration, its substance's over its compartment's (`mmole/litre`),
    /// where the file gives both; also for a species the model counts as an amount, as the
    /// engine's results hold it as a concentration.
    pub units: Option<String>,
    /// The id of the compartment it is in.
    pub compartment: String,
    /// Whether reactions change it: it is a reactant or a product of one, and no boundary
    /// species. One that only modifies reactions does not react.
    ///
    /// A boundary species that is a reactant does not either, and the simulator still does not
    /// take it for a passive one: see [`Species::boundary`].
    pub reacts: bool,
    /// Whether it is a boundary species: reactions may name it but do not change it. It is no
    /// state of the model, unless a rate rule makes it one.
    pub boundary: bool,
    /// Whether nothing changes it over a run.
    pub constant: bool,
    /// Whether the model's math counts it as an amount and not as a concentration.
    pub amount: bool,
    /// The rule that sets it, if one does.
    pub rule: Option<Rule>,
}

impl Species {
    /// Whether it is a state of the model, which the simulator integrates over a run: reactions
    /// may change it, or a rate rule does.
    pub fn is_state(&self) -> bool {
        match self.rule {
            Some(rule) => rule == Rule::Rate,
            None => !self.boundary && !self.constant,
        }
    }
}

/// A compartment of the model.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Compartment {
    /// Its id.
    pub id: String,
    /// Its name for people, where it has one.
    pub name: Option<String>,
    /// The units of its size, where the file gives them.
    pub units: Option<String>,
    /// Its size, where the file gives one.
    #[cfg_attr(feature = "serde", serde(with = "crate::exact"))]
    pub size: Option<f64>,
    /// Whether it keeps its size over a run.
    pub constant: bool,
    /// The rule that sets its size, if one does.
    pub rule: Option<Rule>,
    /// Whether an initial assignment works out the size it starts at, in place of
    /// [`Compartment::size`].
    pub assigned: bool,
}

/// A parameter of the model.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Parameter {
    /// Its id.
    pub id: String,
    /// Its name for people, where it has one.
    pub name: Option<String>,
    /// Its units, where the file gives them.
    pub units: Option<String>,
    /// Its value, where the file gives one.
    #[cfg_attr(feature = "serde", serde(with = "crate::exact"))]
    pub value: Option<f64>,
    /// Whether the file says nothing of its value. (One it gives as `NaN` is a value to the
    /// simulator, and [`Parameter::value`] has none for it.)
    #[cfg_attr(feature = "serde", serde(default))]
    pub unsaid: bool,
    /// Whether it keeps its value over a run.
    pub constant: bool,
    /// The rule that sets it, if one does.
    pub rule: Option<Rule>,
    /// Whether an initial assignment works out the value it starts at, in place of
    /// [`Parameter::value`].
    pub assigned: bool,
}

/// A stoichiometry with an id: how many of a species a reaction takes or makes.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Stoichiometry {
    /// Its id.
    pub id: String,
    /// The rule that sets it, if one does.
    pub rule: Option<Rule>,
}

/// How a rule sets a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Rule {
    /// It is worked out from the others at every time (an assignment rule).
    Assignment,
    /// It changes at a rate, and so is a state of the model (a rate rule).
    Rate,
}
