use bree_laravel::{Bree, error_response};
use laravel::prelude::*;
use serde::Serialize;

use crate::shipment_eligibility::{Contract, Reason};

#[derive(Debug, Serialize)]
pub struct Eligibility {
    pub eligible: bool,
    pub reason: Reason,
    /// The policy revision that made the decision.
    pub revision: String,
}

/// `POST /api/shipments/eligibility` with the contract's input as the body.
///
/// The body goes to Bree unparsed, so the contract (not this handler) decides
/// what a valid request is, and malformed input comes back as Bree's
/// `invalid_input` error with every violation listed.
pub async fn eligibility(bree: Inject<Bree>, request: Request) -> laravel::Result<Response> {
    let input: serde_json::Value = request.json()?;
    Ok(match bree.decide_value::<Contract>(input) {
        Ok(decision) => Json(Eligibility {
            eligible: decision.output.eligible,
            reason: decision.output.reason,
            revision: decision.revision,
        })
        .into_response(),
        Err(error) => error_response(&error),
    })
}
