//! `subgraphs_agent`: a supervisor plans a trip with one executor for flights, one for hotels and one for the rest.

use agent_framework_ag_ui::AgUiWorkflow;
use agent_framework_core::types::Message;
use agent_framework_workflows::{
    DataValue, Executor, ExecutorBuilder, HandlerResult, Workflow, WorkflowBuilder,
};
use serde_json::{Value, json};

use super::endpoint::event;
use super::workflow::{Dict, Open, dict};

const STATE: &str = "subgraphs_state";

const PLACES: [(&str, &str); 4] = [
    ("Pier 39", "activity"),
    ("Golden Gate Bridge", "activity"),
    ("Swan Oyster Depot", "restaurant"),
    ("Tartine Bakery", "restaurant"),
];

fn flight(airline: &str, price: &str, duration: &str) -> Value {
    json!({
        "airline": airline,
        "departure": "Amsterdam (AMS)",
        "arrival": "San Francisco (SFO)",
        "price": price,
        "duration": duration,
    })
}

pub fn klm() -> Value {
    flight("KLM", "$650", "11h 30m")
}

pub fn united() -> Value {
    flight("United", "$720", "12h 15m")
}

fn hotel(name: &str, location: &str, price: &str, rating: &str) -> Value {
    json!({"name": name, "location": location, "price_per_night": price, "rating": rating})
}

pub fn ritz() -> Value {
    hotel("The Ritz-Carlton", "Nob Hill", "$550/night", "4.8 stars")
}

fn hotels() -> Value {
    json!([
        hotel(
            "Hotel Zephyr",
            "Fisherman's Wharf",
            "$280/night",
            "4.2 stars"
        ),
        ritz(),
        hotel("Hotel Zoe", "Union Square", "$320/night", "4.4 stars"),
    ])
}

fn say(ctx: &Open, words: &str) {
    let id = uuid::Uuid::new_v4().to_string();
    for one in [
        json!({"type": "TEXT_MESSAGE_START", "messageId": id, "role": "assistant"}),
        json!({"type": "TEXT_MESSAGE_CONTENT", "messageId": id, "delta": words}),
        json!({"type": "TEXT_MESSAGE_END", "messageId": id}),
    ] {
        ctx.output(DataValue::new(event(&one)));
    }
}

/// Changes the state of the trip, and shows it.
fn change(ctx: &Open, agent: &str, step: &str, more: impl FnOnce(&mut Value)) -> HandlerResult {
    let start = || {
        json!({
            "itinerary": {},
            "experiences": [],
            "flights": [],
            "hotels": [],
        })
    };
    let mut state = ctx.get_state::<Value>(STATE)?.unwrap_or_else(start);
    state["active_agent"] = json!(agent);
    state["planning_step"] = json!(step);
    more(&mut state);
    ctx.set_state(STATE, state.clone())?;
    let shown = json!({"type": "STATE_SNAPSHOT", "snapshot": state});
    ctx.output(DataValue::new(event(&shown)));
    Ok(())
}

fn ask_flight(ctx: &Open) {
    let question = json!({
        "message": "Choose the flight you want. I recommend KLM because it is cheaper and usually on time.",
        "options": [klm(), united()],
        "recommendation": klm(),
        "agent": "flights",
    });
    ctx.ask_with_id::<_, Dict>("flights-choice", dict(&question));
}

fn ask_hotel(ctx: &Open) {
    let question = json!({
        "message": "Choose your hotel. I recommend Hotel Zoe for the best value in a central location.",
        "options": hotels(),
        "recommendation": hotels()[2],
        "agent": "hotels",
    });
    ctx.ask_with_id::<_, Dict>("hotels-choice", dict(&question));
}

fn supervisor() -> ExecutorBuilder {
    Executor::builder("supervisor_agent")
        .on(|_: Vec<Message>, ctx: Open| async move {
            change(&ctx, "supervisor", "start", |_| ())?;
            say(&ctx, "Supervisor: I will plan your trip.");
            change(&ctx, "flights", "collecting_flights", |state| {
                state["flights"] = json!([klm(), united()]);
            })?;
            ctx.send_to("flights_agent", "present".to_owned());
            Ok(())
        })
        .on(|_: String, ctx: Open| async move {
            change(&ctx, "supervisor", "complete", |_| ())?;
            say(&ctx, "Supervisor: Your itinerary is ready.");
            Ok(())
        })
}

fn flights() -> ExecutorBuilder {
    Executor::builder("flights_agent")
        .on(|_: String, ctx: Open| async move {
            say(&ctx, "Flights Agent: I found two flights.");
            ask_flight(&ctx);
            Ok(())
        })
        .on_answer(|_: Dict, answer: Dict, ctx: Open| async move {
            let Some(airline) = answer.get("airline").and_then(Value::as_str) else {
                say(&ctx, "Flights Agent: Please choose a flight.");
                ask_flight(&ctx);
                return Ok(());
            };
            let words = format!("Flights Agent: I will book the {airline} flight.");
            change(&ctx, "flights", "booking_flight", |state| {
                state["itinerary"]["flight"] = json!(answer);
            })?;
            say(&ctx, &words);
            change(&ctx, "hotels", "collecting_hotels", |state| {
                state["hotels"] = hotels();
            })?;
            ctx.send_to("hotels_agent", "present".to_owned());
            Ok(())
        })
}

fn hotel_desk() -> ExecutorBuilder {
    Executor::builder("hotels_agent")
        .on(|_: String, ctx: Open| async move {
            say(&ctx, "Hotels Agent: I found three hotels.");
            ask_hotel(&ctx);
            Ok(())
        })
        .on_answer(|_: Dict, answer: Dict, ctx: Open| async move {
            let Some(name) = answer.get("name").and_then(Value::as_str) else {
                say(&ctx, "Hotels Agent: Please choose a hotel.");
                ask_hotel(&ctx);
                return Ok(());
            };
            let words = format!("Hotels Agent: {name} is booked.");
            change(&ctx, "hotels", "booking_hotel", |state| {
                state["itinerary"]["hotel"] = json!(answer);
            })?;
            say(&ctx, &words);
            change(&ctx, "experiences", "curating_experiences", |state| {
                let place = |(name, kind)| json!({"name": name, "type": kind});
                state["experiences"] = PLACES.map(place).into_iter().collect();
            })?;
            ctx.send_to("experiences_agent", "plan".to_owned());
            Ok(())
        })
}

fn experiences() -> ExecutorBuilder {
    Executor::builder("experiences_agent").on(|_: String, ctx: Open| async move {
        say(
            &ctx,
            "Experiences Agent: I planned activities and restaurants.",
        );
        ctx.send_to("supervisor_agent", "finalize".to_owned());
        Ok(())
    })
}

fn workflow() -> Workflow {
    let build = |builder: ExecutorBuilder| builder.build().expect("an executor");
    let supervisor = build(supervisor());
    let (flights, hotels) = (build(flights()), build(hotel_desk()));
    let experiences = build(experiences());
    WorkflowBuilder::new(&supervisor)
        .name("subgraphs")
        .edge(&supervisor, &flights)
        .edge(&flights, &hotels)
        .edge(&hotels, &experiences)
        .edge(&experiences, &supervisor)
        .build()
        .expect("a workflow")
}

/// `subgraphs_agent()`
pub fn planner() -> AgUiWorkflow {
    AgUiWorkflow::per_thread(|_| Ok(workflow()))
}
