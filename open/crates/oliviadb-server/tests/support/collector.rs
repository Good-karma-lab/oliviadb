// SPDX-License-Identifier: Apache-2.0

use bytes::Bytes;
use http_body_util::{BodyExt as _, StreamBody};
use hyper::body::{Frame, Incoming};
use hyper::service::service_fn;
use hyper::{Request, Response};
use hyper_util::rt::{TokioExecutor, TokioIo};
use opentelemetry_proto::tonic::collector::metrics::v1::ExportMetricsServiceRequest;
use opentelemetry_proto::tonic::collector::trace::v1::ExportTraceServiceRequest;
use opentelemetry_proto::tonic::{metrics::v1::Metric, trace::v1::Span};
use prost::Message as _;
use std::convert::Infallible;
use std::sync::mpsc::{self, Receiver, Sender};

pub enum Batch {
    Traces(ExportTraceServiceRequest),
    Metrics(ExportMetricsServiceRequest),
}

/// Drain batches after the server's SDK flush has completed.
pub fn collected(rx: &Receiver<Batch>) -> (Vec<Span>, Vec<Metric>) {
    let (mut traces, mut metrics) = (Vec::new(), Vec::new());
    for batch in rx.try_iter() {
        match batch {
            Batch::Traces(t) => traces.extend(t.resource_spans.into_iter().flat_map(|x| x.scope_spans).flat_map(|x| x.spans)),
            Batch::Metrics(m) => metrics.extend(m.resource_metrics.into_iter().flat_map(|x| x.scope_metrics).flat_map(|x| x.metrics)),
        }
    }
    (traces, metrics)
}

/// The two OTLP export services on loopback. `capture=false` consumes batches
/// without queueing them (for throughput benchmarks).
pub async fn start(capture: bool) -> (String, Receiver<Batch>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx) = mpsc::channel();
    let tx = capture.then_some(tx);
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let tx = tx.clone();
            tokio::spawn(async move {
                let svc = service_fn(|r| accept(r, tx.clone()));
                let connection = hyper_util::server::conn::auto::Builder::new(TokioExecutor::new());
                let _ = connection.serve_connection(TokioIo::new(socket), svc).await;
            });
        }
    });
    (url, rx)
}

async fn accept(req: Request<Incoming>, tx: Option<Sender<Batch>>) -> Result<Response<impl hyper::body::Body<Data = Bytes, Error = Infallible>>, Infallible> {
    let path = req.uri().path().to_owned();
    let grpc = req.headers().get("content-type").unwrap().as_bytes().starts_with(b"application/grpc");
    let body = req.into_body().collect().await.unwrap().to_bytes();
    let payload = if grpc {
        assert_eq!(body[0], 0, "uncompressed gRPC message");
        assert_eq!(u32::from_be_bytes(body[1..5].try_into().unwrap()) as usize, body.len() - 5);
        &body[5..]
    } else {
        body.as_ref()
    };
    if let Some(tx) = tx {
        let batch = match path.as_str() {
            "/v1/traces" | "/opentelemetry.proto.collector.trace.v1.TraceService/Export" => Batch::Traces(ExportTraceServiceRequest::decode(payload).unwrap()),
            "/v1/metrics" | "/opentelemetry.proto.collector.metrics.v1.MetricsService/Export" => {
                Batch::Metrics(ExportMetricsServiceRequest::decode(payload).unwrap())
            }
            _ => panic!("unexpected OTLP path: {path}"),
        };
        let _ = tx.send(batch);
    }
    let mut frames = vec![];
    if grpc {
        // Both ExportServiceResponses are empty protobufs on success.
        frames.push(Ok(Frame::data(Bytes::from_static(&[0; 5]))));
        let mut trailers = hyper::HeaderMap::new();
        trailers.insert("grpc-status", hyper::header::HeaderValue::from_static("0"));
        frames.push(Ok(Frame::trailers(trailers)));
    }
    let response = Response::builder().header("content-type", if grpc { "application/grpc" } else { "application/x-protobuf" });
    Ok(response.body(StreamBody::new(tokio_stream::iter(frames))).unwrap())
}
