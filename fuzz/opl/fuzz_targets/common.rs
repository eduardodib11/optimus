use opl::{Arg, Env, Labels, Policy, Request, Risk, Value, Window};

struct World;

impl Env for World {
    fn list_contains(&self, list: &str, item: &str, _: bool) -> Option<bool> {
        (!list.starts_with('x')).then_some(item.len() % 2 == 0)
    }

    fn rate(&self, window: Window) -> Option<u32> {
        (window != Window::Day).then_some(3)
    }
}

/// Avalia a política carregada contra um pedido com os argumentos dos
/// exemplos.
pub fn evaluate(policy: &Policy<'_>, value: &str) {
    let arg = |name| Arg {
        name,
        value: Value::Text(value),
        labels: Labels::EXTERNAL,
    };
    let args = [arg("recipient"), arg("url")];
    let req = Request {
        tool: "web.fetch",
        risk: Risk::R3,
        args: &args,
        context: Labels::LOCAL,
    };
    let decision = policy.evaluate(&req, &World);
    let max = policy.matches(&req, &World).map(|r| r.decision).max();
    assert_eq!(decision, max.unwrap_or(opl::Decision::Allow));
    for rule in policy.matches(&req, &World) {
        assert!(rule.show().count() <= opl::MAX_ITEMS);
    }
}
