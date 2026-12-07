#[splinekit::contract(namespace = "test", module = "limits")]
trait Limits {
    #[mutation]
    #[http(post = "/items", body = "item", body_limit = 0)]
    async fn add(&self, item: String) -> Result<(), ()>;
}

fn main() {}
