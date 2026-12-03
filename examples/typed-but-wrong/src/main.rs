mod rules {
    bree::rules!("rules");
}

fn main() {
    let engine = bree::Engine::embedded(&rules::RULES).expect("the rules load");
    println!("{:?}", engine.rules());
}
