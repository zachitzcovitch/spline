#[splinekit::contract(namespace = "test", module = "limits")]
trait Limits {
    #[query]
    #[http(get = "/items", body_limit = 1024)]
    async fn list(&self) -> Result<Vec<String>, ()>;
}

fn main() {}
