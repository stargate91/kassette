use super::BgJobMsg;
use super::runtime::{send_bg, spawn_worker};
use crossbeam_channel::Sender;
use rb_services::radio;

pub(crate) fn spawn_radio_search(
    query: String,
    tag: String,
    countrycode: String,
    tx: Sender<BgJobMsg>,
) {
    spawn_worker(
        "rb-radio-search",
        tx,
        |err| BgJobMsg::RadioSearchDone(Err(err)),
        move |tx| {
            let res = radio::search_radio_stations(&query, &tag, &countrycode);
            send_bg(tx, BgJobMsg::RadioSearchDone(res));
        },
    );
}

