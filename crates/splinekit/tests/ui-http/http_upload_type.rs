#[splinekit::contract(namespace = "test")]
trait NotAnUpload {
    #[mutation]
    #[http(put = "/files", upload = "file", max_bytes = 10)]
    async fn put(&self, file: String) -> Result<(), ()>;
}

fn main() {}
