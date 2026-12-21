//! One local recognition stream per utterance, sharing the warm model.
use super::*;
use futures_util::{StreamExt, stream};
use roomkit::voice::{AudioChunk, SttProvider};
use tokio::{sync::mpsc as audio, task::JoinHandle};

type Chunk = (bool, Vec<i16>);
pub(super) struct Decoder {
    pub input: audio::Sender<Chunk>,
    pub output: Receiver<(bool, String)>,
    pub warming: Option<Receiver<Result<()>>>,
    pub task: Option<JoinHandle<()>>,
}
impl Decoder {
    pub fn start() -> Result<Self> {
        let files = crate::speech_setup::Installation::discover()?;
        files.require_files()?;
        let (input, rx) = audio::channel(384);
        let (tx, output) = mpsc::channel();
        let (ready, warming) = mpsc::channel();
        let task = crate::runtime().spawn(async move {
            let provider = match crate::providers::speech_for_capture(files).await {
                Ok(provider) => provider,
                Err(error) => {
                    let _ = ready.send(Err(error));
                    return;
                }
            };
            if provider.warmup().await.is_ok() && ready.send(Ok(())).is_ok() {
                timing!("OSKV speech · ready");
                recognize(&provider, rx, tx).await;
            }
            let _ = provider.close().await;
        });
        Ok(Self {
            input,
            output,
            warming: Some(warming),
            task: Some(task),
        })
    }
}
impl Drop for Decoder {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

async fn recognize(
    provider: &dyn SttProvider,
    mut rx: audio::Receiver<Chunk>,
    tx: Sender<(bool, String)>,
) {
    // Limit each stream to its own final, even if the next phrase is queued.
    while let Some(first) = rx.recv().await {
        let source = stream::unfold(
            (Some(first), &mut rx, false),
            |(first, rx, done)| async move {
                if done {
                    return None;
                }
                let (end, pcm) = match first {
                    Some(first) => first,
                    None => rx.recv().await?,
                };
                let bytes: Vec<_> = pcm.into_iter().flat_map(i16::to_le_bytes).collect();
                let mut chunk = AudioChunk::new(bytes.into());
                chunk.is_final = end;
                Some((Ok(chunk), (None, rx, end)))
            },
        )
        .boxed();
        let mut words = provider.transcribe_stream(source, None);
        let mut finished = false;
        while let Some(result) = words.next().await {
            let Ok(result) = result else { return };
            finished = result.is_final;
            if tx.send((finished, result.text.trim().to_owned())).is_err() {
                return;
            }
            if finished {
                break;
            }
        }
        if !finished {
            return;
        }
    }
}
