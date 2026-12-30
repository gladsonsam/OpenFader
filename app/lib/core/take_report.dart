import 'take_check.dart';

/// A place in a take that can be played.
typedef ReportPlace = ({
  int frame,

  /// The track to hear, which is the mix where a track is lost in it.
  int track,
});

/// One thing about one track, with what helps.
class ReportNote {
  final int track;
  final String title, advice;
  final List<ReportPlace> places;

  /// What it is about, where filters help.
  final CheckFinding? finding;

  /// The higher, the sooner it is told.
  final int weight;

  /// Below this it is no more than a detail of one track.
  bool get urgent => weight >= 30;
  const ReportNote(
    this.track,
    this.title,
    this.advice,
    this.weight, [
    this.places = const [],
    this.finding,
  ]);
}

/// What is measured of one track over the whole take.
class ReportTrack {
  final int track;
  final bool silent;
  final double? peakDb, loudDb, typicalDb, noiseDb;
  final int clipped, cutOut;
  final List<int> clippedAt, cutOutAt;
  final double buriedSeconds, soundingSeconds;
  final List<({int start, int end})> buriedAt;
  final List<CheckFinding> findings;

  ReportTrack._(Map<Object?, Object?> value)
    : track = (value['track'] as num).toInt(),
      silent = value['silent'] == true,
      peakDb = _number(value['peak_db']),
      loudDb = _number(value['loud_db']),
      typicalDb = _number(value['typical_db']),
      noiseDb = _number(value['noise_db']),
      clipped = _count(value['clipped']),
      clippedAt = _frames(value['clipped']),
      cutOut = _count(value['cut_out']),
      cutOutAt = _frames(value['cut_out']),
      buriedSeconds = _number(_of(value['buried'], 'seconds')) ?? 0,
      soundingSeconds = _number(_of(value['buried'], 'of_seconds')) ?? 0,
      buriedAt = _stretches(_of(value['buried'], 'places')),
      findings = [
        if (value['findings'] case final List found)
          for (final finding in found) ?CheckFinding.read(finding),
      ];

  /// Too quiet to say more about it: nobody was at it, or far away.
  bool get weak => (peakDb ?? -100) < -30;

  static Object? _of(Object? map, String key) => map is Map ? map[key] : null;
  static double? _number(Object? value) =>
      value is num ? value.toDouble() : null;
  static int _count(Object? times) =>
      _number(_of(times, 'count'))?.toInt() ?? 0;
  static List<int> _frames(Object? times) => [
    if (_of(times, 'frames') case final List frames)
      for (final frame in frames.whereType<num>()) frame.toInt(),
  ];
  static List<({int start, int end})> _stretches(Object? list) => [
    if (list is List)
      for (final one in list)
        if (one case {
          'start_frame': final num start,
          'end_frame': final num end,
        })
          (start: start.toInt(), end: end.toInt()),
  ];
}

/// The report of a take as the recorder computer made it.
class TakeReport {
  final int rate, frames;
  final List<({int start, int end, String name})> songs;
  final Set<int> mixes;
  final List<int> mainMix;
  final List<ReportTrack> tracks;
  const TakeReport(
    this.rate,
    this.frames,
    this.songs,
    this.mixes,
    this.mainMix,
    this.tracks,
  );

  factory TakeReport.read(Object? value, [Object? markers]) {
    if (value
        case {
          'sample_rate': final num rate,
          'frames': final num frames,
          'tracks': final List tracks,
        }
        when rate > 0) {
      final named = [
        if (markers is List)
          for (final marker in markers)
            if (marker case {
              'frame': final num frame,
              'label': final String label,
            })
              (frame: frame, label: label.trim()),
      ];
      List<int> numbers(String key) => [
        if (value[key] case final List list)
          for (final one in list.whereType<num>()) one.toInt(),
      ];
      final songs = ReportTrack._stretches(value['songs']);
      return TakeReport(
        rate.toInt(),
        frames.toInt(),
        [
          for (final (index, song) in songs.indexed)
            (
              start: song.start,
              end: song.end,
              name:
                  named
                      .where((m) => (m.frame - song.start).abs() < rate * 30)
                      .firstOrNull
                      ?.label ??
                  'Song ${index + 1}',
            ),
        ],
        numbers('mixes').toSet(),
        numbers('main_mix'),
        [
          for (final track in tracks)
            if (track is Map && track['track'] is num) ReportTrack._(track),
        ],
      );
    }
    throw const FormatException('Invalid report');
  }

  /// The place as the recorder shows it, with the song.
  String placeOf(int frame) {
    final song = songs
        .where((song) => frame >= song.start && frame < song.end)
        .firstOrNull;
    final at = reportTime(frame / rate);
    return song == null ? at : '$at, ${song.name}';
  }

  /// All that is worth telling, the most important first.
  List<ReportNote> notes(Set<int> leftAlone) {
    final notes = [
      for (final track in tracks)
        if (!leftAlone.contains(track.track) && !track.silent)
          ..._notesOf(track),
    ];
    // A sort that keeps the order of equal ones.
    final order = [for (final (index, note) in notes.indexed) (index, note)]
      ..sort((a, b) {
        final by = b.$2.weight.compareTo(a.$2.weight);
        return by == 0 ? a.$1.compareTo(b.$1) : by;
      });
    return [for (final (_, note) in order) note];
  }

  Iterable<ReportNote> _notesOf(ReportTrack of) sync* {
    final track = of.track;
    List<ReportPlace> at(Iterable<int> frames) => [
      for (final frame in frames.take(_places))
        // A little before, to hear it come.
        (frame: frame < rate ? 0 : frame - rate, track: track),
    ];
    final peak = of.peakDb ?? -100;
    if (of.clipped > 0) {
      yield ReportNote(
        track,
        'Distorts',
        'It hit full scale ${_times(of.clipped)}. '
            'Lower the preamp gain by 6 dB.',
        100,
        at(of.clippedAt),
      );
    } else if (peak > -3) {
      yield ReportNote(
        track,
        'Almost distorts',
        'Peaks at ${_db(peak)}. '
            'Lower the preamp gain by ${_db((peak + 15).roundToDouble())}.',
        60,
      );
    }
    // What sounds in a mix has its own channel.
    if (mixes.contains(track)) return;
    if (of.cutOut > 0) {
      yield ReportNote(
        track,
        'Cuts out',
        'The sound was gone ${_times(of.cutOut)}. '
            'Check the cable, the battery and the wireless signal.',
        90,
        at(of.cutOutAt),
      );
    }
    if (of.weak) {
      yield ReportNote(
        track,
        'Weak signal',
        'Peaks at ${_db(peak)}. If it was used, move closer to the mic '
            'or raise the preamp gain.',
        50,
      );
      return;
    }
    if (of.buriedSeconds >= 30 &&
        of.buriedSeconds >= of.soundingSeconds * 0.25 &&
        mainMix.isNotEmpty) {
      final longest = [...of.buriedAt]
        ..sort((a, b) => (b.end - b.start).compareTo(a.end - a.start));
      final places = longest.take(_places).map((place) => place.start).toList()
        ..sort();
      yield ReportNote(
        track,
        'Hardly heard in the mix',
        'For ${reportTime(of.buriedSeconds)} of '
            '${reportTime(of.soundingSeconds)} in the songs. '
            'Raise it if it should be heard.',
        80,
        [for (final frame in places) (frame: frame, track: mainMix.first)],
      );
    }
    for (final finding in of.findings) {
      final weight = switch (finding.problem) {
        TakeProblem.hum => 70,
        TakeProblem.ring => 40,
        TakeProblem.rumble => 20,
        // Told above, from all of the take.
        TakeProblem.clipping || TakeProblem.hot || TakeProblem.weak => null,
      };
      if (weight == null) continue;
      yield ReportNote(
        track,
        finding.title,
        _sentence(finding.advice),
        weight,
        [(frame: finding.frame, track: track)],
        finding,
      );
    }
    final (noise, sound) = (of.noiseDb, of.typicalDb);
    if (noise != null && sound != null && sound - noise < 25) {
      yield ReportNote(
        track,
        'Steady noise',
        'Only ${_db((sound - noise).roundToDouble())} under the sound. '
            'Check the cable and the gain.',
        45,
      );
    }
  }

  static const _places = 3;
}

/// An input that is louder or quieter than before, in dB.
typedef ReportChange = ({int track, int by});

String reportChangeText(int by) =>
    '${by.abs()} dB ${by < 0 ? 'lower' : 'louder'}';

/// How loud the same input was in an earlier take: each that is clearly louder
/// or quieter now. Null when too few inputs are the same.
/// [before] gives the track that an input had then.
List<ReportChange>? reportChanges(
  TakeReport now,
  TakeReport then,
  int? Function(int track) before,
  Set<int> leftAlone,
) {
  final old = {for (final track in then.tracks) track.track: track};
  var same = 0;
  final changes = <ReportChange>[];
  for (final track in now.tracks) {
    if (now.mixes.contains(track.track)) continue;
    final other = old[before(track.track)];
    if (other == null || then.mixes.contains(other.track)) continue;
    same++;
    if (leftAlone.contains(track.track)) continue;
    final (loud, was) = (track.loudDb, other.loudDb);
    if (loud == null || was == null) continue;
    final by = (loud - was).round();
    if (by.abs() < 4) continue;
    changes.add((track: track.track, by: by));
  }
  final inputs = now.tracks.where((t) => !now.mixes.contains(t.track)).length;
  return same * 2 < inputs || same == 0 ? null : changes;
}

/// The whole report, good to send in a chat.
String reportText({
  required TakeReport report,
  required String name,
  required String Function(int track) nameOf,
  required Set<int> leftAlone,
  String? previousName,
  List<ReportChange>? changes,
}) {
  final notes = report.notes(leftAlone);
  final out = StringBuffer(
    '$name, ${reportTime(report.frames / report.rate)}\n',
  );
  void part(String title, Iterable<String> lines) {
    if (lines.isEmpty) return;
    out.write('\n$title\n');
    for (final line in lines) {
      out.write('- $line\n');
    }
  }

  part('Most important', [
    if (reportFirst(notes).isEmpty) reportNothing(notes),
    for (final (:title, :tracks) in reportFirst(notes))
      '$title: ${tracks.map(nameOf).join(', ')}',
  ]);
  for (final track in reportTracks(notes)) {
    part(nameOf(track), [
      for (final note in notes.where((note) => note.track == track))
        [
          '${note.title}. ${note.advice}',
          if (note.places.isNotEmpty)
            '(${note.places.map((p) => report.placeOf(p.frame)).join('; ')})',
        ].join(' '),
    ]);
  }
  final (:fine, :silent) = report.others(notes, leftAlone);
  if (fine.isNotEmpty) {
    out.write('\nNothing to change: ${fine.map(nameOf).join(', ')}\n');
  }
  if (silent.isNotEmpty) {
    out.write('\nNo sound: ${silent.map(nameOf).join(', ')}\n');
  }
  if (changes != null) {
    part('Compared with $previousName', [
      if (changes.isEmpty) 'As loud as last time',
      for (final change in changes) '${nameOf(change.track)}: ${reportChangeText(change.by)}',
    ]);
  }
  return out.toString();
}

/// Instead of [reportFirst] where that has nothing.
String reportNothing(List<ReportNote> notes) =>
    notes.isEmpty ? 'Nothing to fix' : 'Only small things';

/// The three things that matter most, each with the tracks that have it.
List<({String title, List<int> tracks})> reportFirst(List<ReportNote> notes) {
  final first = <String, List<int>>{};
  for (final note in notes) {
    if (!note.urgent) continue;
    if (first.length == 3 && !first.containsKey(note.title)) continue;
    (first[note.title] ??= []).add(note.track);
  }
  return [
    for (final MapEntry(:key, :value) in first.entries)
      (title: key, tracks: value),
  ];
}

/// The tracks that something is told about, in the order of the take.
List<int> reportTracks(List<ReportNote> notes) =>
    ({for (final note in notes) note.track}.toList())..sort();

extension ReportOthers on TakeReport {
  /// The tracks without a note.
  ({List<int> fine, List<int> silent}) others(
    List<ReportNote> notes,
    Set<int> leftAlone,
  ) {
    final told = {for (final note in notes) note.track};
    final rest = tracks.where(
      (track) =>
          !told.contains(track.track) &&
          !leftAlone.contains(track.track) &&
          !mixes.contains(track.track),
    );
    return (
      fine: [
        for (final track in rest)
          if (!track.silent) track.track,
      ],
      silent: [
        for (final track in rest)
          if (track.silent) track.track,
      ],
    );
  }
}

String _sentence(String text) => text.endsWith('.') ? text : '$text.';
String _times(int count) => count == 1 ? 'once' : '$count times';
String _db(double value) =>
    '${value.toStringAsFixed(value == value.roundToDouble() ? 0 : 1).replaceFirst('-', '−')} dB';

String reportTime(double seconds) {
  final whole = seconds.floor();
  return '${whole ~/ 60}:${(whole % 60).toString().padLeft(2, '0')}';
}
