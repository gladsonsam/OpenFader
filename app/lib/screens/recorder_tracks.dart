import 'recorder.dart';
import 'recorder_track_source.dart';

/// The tracks of a take and the mixer channels that carry their inputs now.
class RecorderTracks {
  RecorderTracks(this._store, this._take);
  final RecorderStore _store;
  final Map<String, dynamic> _take;
  late final _names = recorderChannelNames(_take);

  /// What the mixer sends to the recorder on the lane of this track's input.
  Object? _laneOf(int track, String field) {
    final source = recorderTrackSource(_take, track);
    final sources = _store.state['capture_sources'];
    final values = _store.state[field];
    if (source == null || sources is! List || values is! List) return null;
    final lane = sources.indexOf(source);
    return lane < 0 || lane >= values.length ? null : values[lane];
  }

  List<int> _stripsOf(int track) => switch (_laneOf(track, 'capture_strip_ids')) {
    final List strips => strips.whereType<int>().toList(),
    _ => const [],
  };

  /// The mixer channel that carries this input now.
  int? stripOf(int track) => _stripsOf(track).singleOrNull;

  /// Why [stripOf] has none.
  String noStrip(int track) => _stripsOf(track).length > 1
      ? 'Its input is on several channels of the mixer.'
      : 'This track has no channel on the mixer now.';

  /// The channel gains between the recorded signal and the dynamics of its
  /// channel. Null where the mixer does not tell.
  List<String>? gainsOf(int track) => switch (_laneOf(track, 'capture_gains')) {
    final List gains when gains.every((gain) => gain is String) =>
      gains.cast<String>(),
    _ => null,
  };

  /// How the choice to leave a track alone is kept.
  String keptAs(int track) => leftAloneKey(_take, track);

  String nameOf(int track) => switch (_names[track]) {
    null => 'Track ${track + 1}',
    final name => '${track + 1}, $name',
  };
}
