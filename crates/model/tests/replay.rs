use eshkakon_model::{
    CHANNELS, Channel, DAY, Demo, Detail, Filter, FlowState, HistoryAction as H,
    Intent::*,
    Kind, MINUTES, Page, ROWS, Scenario,
    Source::{A, B},
    Span, Table,
};
use std::path::{Path, PathBuf};

const JUNE_15: usize = 14 * DAY;
const FLOW_A: Channel = Channel::Flow(A, 1);
const FLOW_B: Channel = Channel::Flow(B, 1);

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/demo-30d.sqlite")
}

fn archive() -> Demo {
    let mut m = Demo::default().with_archive(fixture());
    m.dispatch(Navigate(Page::Archive));
    assert_eq!(m.archive_error(), None);
    assert_eq!(m.page(), Page::Archive);
    assert!(m.replay().is_some() && m.paused());
    m
}

#[test]
fn playback_freezes_simulation_and_preserves_independent_speeds() {
    let mut m = Demo::default().with_archive(fixture());
    m.dispatch(Simulate(Scenario::LossB));
    m.dispatch(NextSpeed);
    m.dispatch(Tick);
    let before = m.now().clone();
    let log = m.log().clone();
    m.dispatch(Inspect(Detail::Channel(FLOW_A)));
    m.dispatch(SwitchMode);
    assert_eq!(m.page(), Page::Scheme);
    assert_eq!(m.detail(), None);
    assert!(m.paused());
    assert_eq!(m.speed(), 1);
    m.dispatch(History(H::Seek(0)));
    m.dispatch(NextSpeed);
    m.dispatch(NextSpeed);
    m.dispatch(TogglePause);
    m.dispatch(Tick);
    assert_eq!(m.replay().unwrap().cursor, 15);
    m.dispatch(Simulate(Scenario::Turbidity));
    m.dispatch(SwitchMode);
    assert!(m.replay().is_none());
    assert!(!m.paused());
    assert_eq!(m.speed(), 5);
    assert_eq!(m.scenario(), Scenario::LossB);
    assert_eq!(m.log(), &log);
    assert_eq!(m.now().seconds, before.seconds);
    assert_eq!(m.now().totals, before.totals);
    m.dispatch(Tick);
    assert_eq!(m.now().seconds, before.seconds + 5);

    m.dispatch(Reset);
    assert_eq!(m.scenario(), Scenario::Normal);
    assert_eq!(m.speed(), 1);
    m.dispatch(Navigate(Page::Archive));
    assert_eq!(m.replay().unwrap().cursor, 15);
    assert_eq!(m.speed(), 15);
    assert!(m.paused());
    m.dispatch(SwitchMode);
    assert_eq!(m.page(), Page::Scheme);
}

#[test]
fn missing_archive_is_reported_on_demand_and_simulation_still_runs() {
    let path = fixture().with_file_name("missing-demo-archive.sqlite");
    let mut m = Demo::default().with_archive(path.clone());
    assert_eq!(m.archive_error(), None);
    let start = m.now().seconds;
    m.dispatch(Navigate(Page::Archive));
    assert_eq!(m.page(), Page::Archive);
    let error = m.archive_error().unwrap().to_owned();
    assert!(error.contains("missing-demo-archive.sqlite"));
    assert!(!path.exists());
    assert!(m.replay().is_none());
    m.dispatch(Back);
    m.dispatch(Tick);
    assert_eq!(m.now().seconds, start + 1);
    m.dispatch(Reset);
    assert_eq!(m.archive_error(), None);
    m.dispatch(SwitchMode);
    assert_eq!(m.archive_error(), Some(error.as_str()));
}

#[test]
fn crossing_midnight_changes_the_daily_log_and_calendar_preserves_time() {
    let mut m = archive();
    let midnight = JUNE_15 + DAY;
    m.dispatch(History(H::Seek(midnight - 1)));
    m.dispatch(Navigate(Page::Journal));
    m.dispatch(LogPage(1));
    assert_eq!(m.log_page(), 1);
    assert_eq!(m.log().len(), 30);
    assert!(
        m.log()
            .iter()
            .any(|e| e.kind == Kind::Loss && e.time == 670 * 60)
    );
    m.dispatch(Tick);
    assert_eq!(m.replay().unwrap().cursor, midnight - 1);
    m.dispatch(TogglePause);
    m.dispatch(Tick);
    assert_eq!(m.now().seconds, 0);
    assert_eq!(m.replay().unwrap().day(), 16);
    assert_eq!(m.log_page(), 0);
    assert_eq!(m.log().back().unwrap().time, 4 * 60);
    assert!(
        m.log()
            .iter()
            .any(|e| e.kind == Kind::Loss && e.time == 300 * 60)
    );
    assert!(!m.log().iter().any(|e| e.time == 670 * 60));
    m.dispatch(Step);
    assert_eq!(m.now().seconds, 60);
    assert!(m.paused());
    m.dispatch(Navigate(Page::Archive));
    m.dispatch(History(H::Calendar));
    assert!(m.replay().unwrap().calendar);
    m.dispatch(History(H::ChooseDay(15)));
    assert!(!m.replay().unwrap().calendar);
    assert_eq!(m.replay().unwrap().cursor, JUNE_15 + 1);
    assert_eq!(m.replay().unwrap().minute_rows(), JUNE_15..JUNE_15 + ROWS);
}

#[test]
fn jump_from_washes_opens_scheme_at_the_chosen_filter_cycle() {
    let mut m = archive();
    m.dispatch(History(H::Seek(JUNE_15)));
    m.dispatch(History(H::Tab(Table::Washes)));
    let r = m.replay().unwrap();
    assert_eq!(r.washes().count(), 12);
    let wash = *r.washes().find(|w| w.filter == 9).unwrap();
    assert_eq!(wash.start, JUNE_15 + 600);
    m.dispatch(History(H::Jump(wash.start)));
    assert_eq!(m.page(), Page::Scheme);
    assert_eq!(m.filter(9), Some(Filter::Washing));
    assert_eq!(m.wash_progress().unwrap().seconds, 0);
    m.dispatch(Step);
    assert_eq!(m.wash_progress().unwrap().seconds, 60);
    assert!(m.wash_progress().unwrap().volume > 0.);
    m.dispatch(History(H::Seek(wash.end)));
    assert_eq!(m.filter(9), Some(Filter::Standby));
    assert_eq!(m.washing(), None);
    assert!((m.totals(Channel::Flow(A, 3)).unwrap()[0] - wash.volume).abs() < 1e-8);
}

#[test]
fn loss_leaves_a_trend_gap_and_only_affected_counters_are_partial() {
    let mut m = archive();
    let loss = JUNE_15 + 670;
    m.dispatch(History(H::Seek(loss)));
    assert_eq!(m.scenario(), Scenario::LossA);
    assert_eq!(m.age(A), Some(60));
    assert_eq!(m.flow_state(FLOW_A), FlowState::Missing);
    assert_eq!(m.totals(FLOW_A), None);
    assert_eq!(m.filter(1), None);
    assert!(m.value(FLOW_B).is_some());
    m.dispatch(History(H::Shift(15)));
    assert_eq!(m.age(A), Some(0));
    assert!(m.totals(FLOW_A).is_some());
    assert_eq!(m.partial(FLOW_A), [true; 3]);
    assert_eq!(m.partial(FLOW_B)[..2], [false; 2]);
    let trend: Vec<_> = m.trend(FLOW_A).collect();
    assert_eq!(trend.len(), 61);
    assert!(trend[..45].iter().all(Option::is_some));
    assert_eq!(trend[45..60], [None; 15]);
    assert_eq!(trend[60], m.value(FLOW_A));
    m.dispatch(History(H::Period(Span::Hour)));
    let r = m.replay().unwrap();
    // Independent SQL aggregates for samples.a_r1 on June 15 from 11:00 through 11:59.
    assert_eq!(r.stats(FLOW_A), (Some([1650., 74822. / 45., 1671.]), 45));
    assert_eq!(r.stats(FLOW_B).1, 60);
    m.dispatch(History(H::Seek(JUNE_15 + 720)));
    assert_eq!(m.partial(FLOW_A), [false, true, true]);
    assert_eq!(m.replay().unwrap().stats(FLOW_A).1, 60);
    m.dispatch(History(H::Period(Span::Day)));
    assert_eq!(m.replay().unwrap().stats(FLOW_A).1, DAY - 15);
    m.dispatch(History(H::Seek(JUNE_15 + 855)));
    assert_eq!(m.scenario(), Scenario::LossB);
    assert_eq!(m.volumes(), None);
    assert!(m.value(FLOW_A).is_some());
    m.dispatch(History(H::Seek(JUNE_15 + 960)));
    assert_eq!(m.scenario(), Scenario::Turbidity);
    m.dispatch(History(H::Seek(JUNE_15 + DAY)));
    assert_eq!(m.partial(FLOW_A), [false, false, true]);
}

#[test]
fn channel_filter_keeps_selection_valid_across_chart_periods() {
    let mut m = archive();
    m.dispatch(History(H::Source(Some(B))));
    let r = m.replay().unwrap();
    assert_eq!(r.channel, FLOW_B);
    assert!(r.channels().all(|c| c.source() == B));
    m.dispatch(History(H::Select(Channel::Chlorine)));
    m.dispatch(History(H::Select(FLOW_A)));
    m.dispatch(History(H::Tab(Table::Channels)));
    assert_eq!(m.replay().unwrap().table_page, 1);
    m.dispatch(History(H::Seek(MINUTES - 1)));
    for (period, width) in [
        (Span::Hour, 60),
        (Span::SixHours, 360),
        (Span::Day, DAY),
        (Span::Week, 7 * DAY),
        (Span::Month, MINUTES),
    ] {
        m.dispatch(History(H::Period(period)));
        let r = m.replay().unwrap();
        assert_eq!(r.channel, Channel::Chlorine);
        assert_eq!(r.range(), MINUTES - width..MINUTES);
    }
    m.dispatch(History(H::Source(Some(A))));
    assert_eq!(m.replay().unwrap().channel, FLOW_A);
    assert_eq!(m.replay().unwrap().table_page, 0);
    m.dispatch(History(H::Source(None)));
    assert_eq!(m.replay().unwrap().channels().count(), CHANNELS.len());
}

#[test]
fn accelerated_playback_stops_at_last_frame_until_explicit_restart() {
    let mut m = archive();
    m.dispatch(History(H::Seek(MINUTES - 3)));
    m.dispatch(NextSpeed);
    m.dispatch(TogglePause);
    m.dispatch(Tick);
    assert!(m.paused());
    m.dispatch(Tick);
    m.dispatch(Step);
    assert_eq!(m.replay().unwrap().cursor, MINUTES - 1);
    assert_eq!(m.now().seconds, 86_340);
    assert_eq!(m.replay().unwrap().minute_rows(), MINUTES - ROWS..MINUTES);
    m.dispatch(TogglePause);
    assert_eq!(m.replay().unwrap().cursor, 0);
    assert!(!m.paused());
    assert_eq!(m.trend(FLOW_A).flatten().count(), 1);
    m.dispatch(Tick);
    assert_eq!(m.replay().unwrap().cursor, 5);
    m.dispatch(History(H::Shift(-60)));
    assert_eq!(m.replay().unwrap().cursor, 0);
    assert!(m.paused());
}
