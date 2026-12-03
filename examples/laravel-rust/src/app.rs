use laravel::Application;
use laravel::foundation::ApplicationBuilder;

use crate::{routes, rules};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(bree_laravel::BreeServiceProvider::new(&rules::RULES));
        })
        .with_routing(|routing, _| {
            routing.api(routes::api::routes).health("/up");
        })
}

pub fn create() -> Application {
    configure().create()
}
