use std::collections::BTreeMap;
use syn::{Expr, FnArg, Pat, Signature, Type};

#[derive(Default)]
pub(super) struct Executors(Vec<BTreeMap<String, bool>>);

impl Executors {
    pub fn enter(&mut self) {
        self.0.push(BTreeMap::new());
    }

    pub fn leave(&mut self) {
        self.0.pop();
    }

    pub fn function(signature: &Signature) -> Self {
        let mut out = Self::default();
        out.enter();
        for argument in &signature.inputs {
            if let FnArg::Typed(arg) = argument {
                out.bind(&arg.pat, executor_type(&arg.ty));
            }
        }
        out
    }

    pub fn bind(&mut self, pattern: &Pat, is_executor: bool) {
        match pattern {
            Pat::Ident(pat) => {
                if let Some(scope) = self.0.last_mut() {
                    scope.insert(pat.ident.to_string(), is_executor);
                }
            }
            Pat::Type(pat) => self.bind(&pat.pat, is_executor || executor_type(&pat.ty)),
            _ => {}
        }
    }

    pub fn recognizes(&self, expr: &Expr) -> bool {
        match expr {
            Expr::MethodCall(call) => {
                call.method == "background_executor"
                    || call.method == "foreground_executor"
                    || (call.method == "clone" && self.recognizes(&call.receiver))
            }
            Expr::Path(path) if path.qself.is_none() => path.path.get_ident().is_some_and(|id| {
                self.0
                    .iter()
                    .rev()
                    .find_map(|scope| scope.get(&id.to_string()))
                    .copied()
                    == Some(true)
            }),
            Expr::Paren(expr) => self.recognizes(&expr.expr),
            Expr::Reference(expr) => self.recognizes(&expr.expr),
            _ => false,
        }
    }
}

fn executor_type(ty: &Type) -> bool {
    match ty {
        Type::Path(path) => path.path.segments.last().is_some_and(|segment| {
            matches!(
                segment.ident.to_string().as_str(),
                "BackgroundExecutor" | "ForegroundExecutor"
            )
        }),
        Type::Reference(ty) => executor_type(&ty.elem),
        _ => false,
    }
}
