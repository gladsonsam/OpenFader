/// What a track of a take is called in the list of what is left alone.
String leftAloneKey(Map<String, dynamic> take, int track) =>
    recorderTrackSource(take, track) ?? 'track:${track + 1}';

/// The input of the mixer that a track was recorded from.
String? recorderTrackSource(Map<String, dynamic> take, int track) {
  final manifest = take['manifest'];
  Object? of(String field) =>
      take[field] ?? (manifest is Map ? manifest[field] : null);
  final sources = of('playback_sources') ?? of('capture_sources');
  final source = sources is List && track < sources.length
      ? sources[track]
      : null;
  return source is String && source.isNotEmpty ? source : null;
}
