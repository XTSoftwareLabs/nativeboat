use super::*;

/// Forked children run the program's own executable, or the child
/// executable beside it once the program names one; a child executable
/// started without a fork to run says what it is for.
#[test]
fn children_run_the_child_executable_beside_the_program() {
    let mut realm = Realm::new();
    let binding = Value::Object(binding(&mut realm));
    let executable = ops::get_named(&mut realm, &binding, "executable").unwrap();
    let path = |realm: &mut Realm| {
        let value = ops::call(realm, &executable, binding.clone(), &[]).unwrap();
        match value {
            Value::String(path) => Some(path.to_rust_lossy()),
            _ => None,
        }
    };
    assert_eq!(path(&mut realm), None);
    use_executable("child-node.exe");
    let own = crate::platform::executable_path().unwrap().to_rust_lossy();
    let folder = own.rsplit_once('\\').unwrap().0;
    assert_eq!(path(&mut realm), Some(format!("{folder}\\child-node.exe")));
    assert_eq!(not_a_child(), 1);
}
