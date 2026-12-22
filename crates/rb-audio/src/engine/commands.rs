use crate::AudioCommand;
use crossbeam_channel::Receiver;

pub(crate) fn coalesce_commands(
    first: AudioCommand,
    rx: &Receiver<AudioCommand>,
) -> Vec<AudioCommand> {
    let mut out = Vec::with_capacity(4);
    for cmd in std::iter::once(first).chain(rx.try_iter()) {
        match &cmd {
            AudioCommand::SeekMs(_) => {
                if let Some(pos) = out.iter().rposition(|c| matches!(c, AudioCommand::SeekMs(_))) {
                    let has_reset_after = out[pos + 1..]
                        .iter()
                        .any(|c| matches!(c, AudioCommand::PlayTrack { .. } | AudioCommand::Stop));
                    if !has_reset_after {
                        out.remove(pos);
                    }
                }
            }
            AudioCommand::PlayTrack { .. } | AudioCommand::Stop => {
                out.retain(|c| !matches!(c, AudioCommand::SeekMs(_)));
            }
            AudioCommand::SetEq(_) => out.retain(|c| !matches!(c, AudioCommand::SetEq(_))),
            AudioCommand::SetCrossfeed(_) => {
                out.retain(|c| !matches!(c, AudioCommand::SetCrossfeed(_)));
            }
            AudioCommand::SetLimiter(_) => {
                out.retain(|c| !matches!(c, AudioCommand::SetLimiter(_)));
            }
            AudioCommand::SetDither(_) => {
                out.retain(|c| !matches!(c, AudioCommand::SetDither(_)));
            }
            AudioCommand::QueueNext(_) => {
                out.retain(|c| !matches!(c, AudioCommand::QueueNext(_)));
            }
            _ => {}
        }
        out.push(cmd);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossbeam_channel::unbounded;

    #[test]
    fn coalesce_commands_collapses_scrub_seeks_but_preserves_play_then_seek() {
        let (tx, rx) = unbounded();
        tx.send(AudioCommand::SeekMs(200)).unwrap();
        tx.send(AudioCommand::SeekMs(500)).unwrap();
        tx.send(AudioCommand::Stop).unwrap();
        tx.send(AudioCommand::SeekMs(900)).unwrap();
        let out = coalesce_commands(AudioCommand::SeekMs(100), &rx);
        assert_eq!(out.len(), 2);
        assert!(matches!(out[0], AudioCommand::Stop));
        assert!(matches!(out[1], AudioCommand::SeekMs(900)));
    }
}

