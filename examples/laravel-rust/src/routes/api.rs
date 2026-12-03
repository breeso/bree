use laravel::prelude::*;

use crate::handlers::shipments;

pub fn routes(route: &mut Router) {
    route.post("/shipments/eligibility", shipments::eligibility);
}
