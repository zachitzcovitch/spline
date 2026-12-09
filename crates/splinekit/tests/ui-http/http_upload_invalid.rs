#[splinekit::contract(namespace = "test")]
trait NotLast {
    #[mutation]
    #[http(put = "/files/{name}", upload = "file", max_bytes = 10)]
    async fn put(&self, file: splinekit::Upload, name: String) -> Result<(), ()>;
}

#[splinekit::contract(namespace = "test")]
trait WithBody {
    #[mutation]
    #[http(post = "/files", body = "meta", upload = "file", max_bytes = 10)]
    async fn put(&self, meta: String, file: splinekit::Upload) -> Result<(), ()>;
}

#[splinekit::contract(namespace = "test")]
trait OnDelete {
    #[mutation]
    #[http(delete = "/files", upload = "file", max_bytes = 10)]
    async fn put(&self, file: splinekit::Upload) -> Result<(), ()>;
}

#[splinekit::contract(namespace = "test")]
trait NoLimit {
    #[mutation]
    #[http(put = "/files", upload = "file")]
    async fn put(&self, file: splinekit::Upload) -> Result<(), ()>;
}

#[splinekit::contract(namespace = "test")]
trait Unknown {
    #[mutation]
    #[http(put = "/files", upload = "missing", max_bytes = 10)]
    async fn put(&self, file: splinekit::Upload) -> Result<(), ()>;
}

#[splinekit::contract(namespace = "test")]
trait BadType {
    #[mutation]
    #[http(put = "/files", upload = "file", max_bytes = 10, accept = ["text"])]
    async fn put(&self, file: splinekit::Upload) -> Result<(), ()>;
}

#[splinekit::contract(namespace = "test")]
trait LimitWithoutUpload {
    #[mutation]
    #[http(post = "/files", body = "meta", max_bytes = 10)]
    async fn put(&self, meta: String) -> Result<(), ()>;
}

fn main() {}
