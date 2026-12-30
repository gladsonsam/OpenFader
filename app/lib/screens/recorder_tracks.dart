import 'dart:convert';

import 'package:shared_preferences/shared_preferences.dart';

import 'recorder.dart';

/// The tracks of a take and the mixer channels that carry their inputs now.
class RecorderTracks {
  RecorderTracks(this._store, this._take);
  final RecorderStore _store;
  final Map<String, dynamic> _take;
  late final _names = recorderChannelNames(_take);

  Object? _ofTake(String field) {
    final manifest = _take['manifest'];
    return _take[field] ?? (manifest is Map ? manifest[field] : null);
  }

  /// The input of the mixer that a track was recorded from.
  String? _sourceOf(int track) {
    final sources = _ofTake('playback_sources') ?? _ofTake('capture_sources');
    final source = sources is List && track < sources.length
        ? sources[track]
        : null;
    return source is String && source.isNotEmpty ? source : null;
  }

  /// What the mixer sends to the recorder on the lane of this track's input.
  Object? _laneOf(int track, String field) {
    final source = _sourceOf(track);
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
  String keptAs(int track) => _sourceOf(track) ?? 'track:${track + 1}';

  String nameOf(int track) => switch (_names[track]) {
    null => 'Track ${track + 1}',
    final name => '${track + 1}, $name',
  };
}

const _leftKey = 'openfader.recorder.checkLeft.v1';

/// Inputs that nobody wants to hear about, such as a mic known to be broken.
Future<Set<String>> readTracksLeft() async {
  final prefs = await SharedPreferences.getInstance();
  final saved = jsonDecode(prefs.getString(_leftKey) ?? '[]');
  return saved is List ? saved.whereType<String>().toSet() : {};
}

/// False where this device did not keep it.
Future<bool> keepTracksLeft(Set<String> left) async {
  try {
    final prefs = await SharedPreferences.getInstance();
    return await prefs.setString(_leftKey, jsonEncode([...left]));
  } catch (_) {
    return false;
  }
}
