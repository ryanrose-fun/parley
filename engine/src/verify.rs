use super::*;
use std::collections::BTreeMap;
#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Contract {
    pub verifier: String,
    rules: Vec<Rule>,
}
#[derive(Serialize, Deserialize, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Rule {
    Equals { field: String, value: Value },
    AtLeast { field: String, value: i64 },
    AtMost { field: String, value: i64 },
    UniqueCount { field: String, min: u32 },
}
#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub submission: String,
    facts: BTreeMap<String, Value>,
}
#[derive(Serialize, Deserialize)]
pub struct Decision {
    pub evidence: Evidence,
    pub failures: Vec<usize>,
    pub at: i64,
    pub verifier: String,
}
impl Contract {
    pub fn validate(&self, db: &dyn Store, seller: &str) -> Result<()> {
        ensure(
            self.verifier != seller
                && valid(&self.verifier)
                && (1..=32).contains(&self.rules.len()),
            BAD,
        )?;
        ensure(
            !db.rows(
                "SELECT id FROM principals WHERE id=? AND role='owner'",
                params![self.verifier],
            )?
            .is_empty(),
            BAD,
        )?;
        for r in &self.rules {
            let field = match r {
                Rule::Equals { field, value } => {
                    ensure(
                        value.is_boolean() || value.is_string() || value.is_i64(),
                        BAD,
                    )?;
                    field
                }
                Rule::AtLeast { field, .. } | Rule::AtMost { field, .. } => field,
                Rule::UniqueCount { field, min } => {
                    ensure(*min > 0, BAD)?;
                    field
                }
            };
            ensure(valid(field), BAD)?;
        }
        Ok(())
    }
    pub fn evaluate(&self, db: &dyn Store, evidence: Evidence) -> Result<Decision> {
        let mut failures = vec![];
        let facts = &evidence.facts;
        for (i, rule) in self.rules.iter().enumerate() {
            let pass = match rule {
                Rule::Equals { field, value } => facts.get(field) == Some(value),
                Rule::AtLeast { field, value } => facts
                    .get(field)
                    .and_then(Value::as_i64)
                    .is_some_and(|v| v >= *value),
                Rule::AtMost { field, value } => facts
                    .get(field)
                    .and_then(Value::as_i64)
                    .is_some_and(|v| v <= *value),
                Rule::UniqueCount { field, min } => {
                    facts.get(field).and_then(Value::as_array).is_some_and(|v| {
                        let mut set = std::collections::HashSet::new();
                        v.len() >= *min as usize
                            && v.iter().all(|x| {
                                x.as_str()
                                    .is_some_and(|s| !s.trim().is_empty() && set.insert(s.trim()))
                            })
                    })
                }
            };
            if !pass {
                failures.push(i)
            }
        }
        Ok(Decision {
            evidence,
            failures,
            verifier: self.verifier.clone(),
            at: now(db)?,
        })
    }
}
