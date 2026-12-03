use bree_laravel::{Bree, error_response};
use laravel::prelude::*;
use serde::Serialize;

use crate::rules::shipment_eligibility::{self, Reason};

#[derive(Debug, Serialize)]
pub struct Eligibility {
    pub eligible: bool,
    pub reason: Reason,
    /// Which version of the rule decided: a digest of its source.
    pub digest: String,
}

/// `POST /api/shipments/eligibility` with the rule's input as the body.
///
/// The body goes to Bree as JSON, so the rule's `Input` type (not this
/// handler) decides what a valid request is. Bad input comes back as
/// Bree's `invalid_input` error, with every problem listed.
pub async fn eligibility(bree: Inject<Bree>, request: Request) -> laravel::Result<Response> {
    let input: serde_json::Value = request.json()?;
    Ok(
        match bree.decide_value::<shipment_eligibility::Rule>(input) {
            Ok(decision) => Json(Eligibility {
                eligible: decision.output.eligible,
                reason: decision.output.reason,
                digest: decision.digest,
            })
            .into_response(),
            Err(error) => error_response(&error),
        },
    )
}
