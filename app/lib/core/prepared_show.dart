import 'dart:convert';

import 'package:flutter/foundation.dart';

/// A model a show can be made for without a mixer, and what was done so far.
typedef PreparedModel = ({
  String driver,
  String model,
  String label,
  int edits,
  bool taken,
  bool open,

  /// What is wrong with the saved show, in plain words.
  String? problem,
});

/// A prepared show as the engine wrote it, for a backup.
class PreparedCopy {
  final String driver, model, label;
  final int edits;
  final Map<String, dynamic> show;
  const PreparedCopy({
    required this.driver,
    required this.model,
    required this.label,
    required this.edits,
    required this.show,
  });

  /// Throws a [FormatException] where it is not one.
  factory PreparedCopy.fromJson(Map<String, dynamic> json) => switch (json) {
    {
      'driver': final String driver,
      'model': final String model,
      'label': final String label,
      'show': final Map<String, dynamic> show,
    } =>
      PreparedCopy(
        driver: driver,
        model: model,
        label: label,
        edits: switch (json['edits']) {
          final int edits => edits,
          _ => 0,
        },
        show: show,
      ),
    _ => throw const FormatException(),
  };

  Map<String, Object> toJson() => {
    'driver': driver,
    'model': model,
    'label': label,
    'edits': edits,
    'show': show,
  };

  bool sameModel(PreparedCopy other) =>
      driver == other.driver && model == other.model;

  /// Both were written by the engine, which keeps one order.
  bool sameShow(PreparedCopy other) =>
      jsonEncode(show) == jsonEncode(other.show);
}

/// What the prepared shows of a backup meet on this device. There is one show
/// for each model.
class PreparedMeeting {
  /// Another show of the model is here already, and which one is meant.
  final List<({PreparedCopy here, PreparedCopy backup, bool open})> both;

  /// Models that this version does not know.
  final List<PreparedCopy> unknown;
  const PreparedMeeting({this.both = const [], this.unknown = const []});
}

/// The parts of a show that go to a mixer together.
enum PreparedPart {
  names('Names, colors and icons', usual: true),
  processing('Channel EQ and dynamics', usual: true),
  levels('Levels and mutes', alone: true),
  preamp('Preamp gain and input', alone: true),
  sends('Sends'),
  effects('Effects'),
  mixes('Mixes and groups', alone: true),
  main('Main mix', alone: true),
  other('Other settings');

  final String label;

  /// Chosen from the start. The others can be heard at once, or depend on
  /// what is plugged in.
  final bool usual;

  /// Never sent for the sake of another setting, only when it is chosen.
  final bool alone;
  const PreparedPart(this.label, {this.usual = false, this.alone = false});
}

/// One setting that the mixer has at another value than the show.
typedef PreparedDifference = ({
  int id,
  PreparedPart part,

  /// The [PreparedPlace] it is listed under.
  String place,

  /// Every strip that it changes, by name.
  String title,
  String setting,
  String from,
  String to,

  /// The other differences without which this one means something else.
  List<int> needs,

  /// The protected strips it would change, by key.
  List<String> reaches,
});

/// An effect slot with other contents than in the show. [on] is set where the
/// effect gets heard, or is no longer heard.
typedef PreparedEffect = ({
  int slot,
  String from,
  String to,
  int values,
  bool? on,
  List<String> reaches,
});

/// A strip, or the strips that the mixer changes together.
typedef PreparedPlace = ({String id, String label, List<String> keys});

/// Why a setting that another one needs is not sent.
enum PreparedHold {
  protected('is protected'),
  unchosen('is not chosen');

  final String words;
  const PreparedHold(this.words);
}

/// What of a comparison goes to the mixer.
class PreparedChoice {
  /// All of it, with [along].
  final List<PreparedDifference> rows;
  final List<int> effects;

  /// From parts that nobody looked at, because a chosen setting needs them.
  final List<PreparedDifference> along;

  /// Chosen, but not sent without the one it needs, which is not sent either.
  final List<PreparedHeld> held;

  /// Chosen, but not sent because they change something protected.
  final List<PreparedDifference> kept;

  /// The protected strips that nobody opened.
  final Set<String> closed;
  const PreparedChoice({
    required this.rows,
    required this.effects,
    required this.along,
    required this.held,
    required this.kept,
    required this.closed,
  });

  int get count => rows.length + effects.length;
}

typedef PreparedHeld = ({
  PreparedDifference row,
  PreparedDifference needs,
  PreparedHold why,
});

/// Where the connected mixer and a show differ.
class PreparedReview {
  final int id;
  final String label;
  final List<PreparedDifference> rows;
  final List<PreparedEffect> effects;

  /// What of the show this mixer does not have, in plain words.
  final List<String> lacks;

  /// Settings that are the same already.
  final int same;

  /// Where [rows] are, in their order.
  final List<PreparedPlace> places;
  const PreparedReview({
    required this.id,
    required this.label,
    required this.rows,
    required this.effects,
    required this.lacks,
    required this.same,
    required this.places,
  });

  bool get empty => count == 0;
  int get count => rows.length + effects.length;

  /// How many of them would change a protected strip.
  int get guarded =>
      rows.where((row) => row.reaches.isNotEmpty).length +
      effects.where((row) => row.reaches.isNotEmpty).length;

  /// In the order of [PreparedPart].
  List<PreparedPart> get parts => [
    for (final part in PreparedPart.values)
      if (inPart(part) > 0) part,
  ];

  int inPart(PreparedPart part) => part == PreparedPart.effects
      ? effects.length
      : rows.where((row) => row.part == part).length;

  /// What is sent of [parts] in [places], without what changes a [closed]
  /// strip. Nothing goes along from a place that is not chosen, or from a part
  /// in [refused], which somebody took out.
  PreparedChoice choose({
    required Set<PreparedPart> parts,
    required Set<PreparedPart> refused,
    required Set<String> places,
    required Set<int> slots,
    required Set<String> closed,
  }) {
    final byId = {for (final row in rows) row.id: row};
    bool open(PreparedDifference row) => !row.reaches.any(closed.contains);
    bool wanted(PreparedDifference row) =>
        parts.contains(row.part) && places.contains(row.place);
    bool chosen(PreparedDifference row) => wanted(row) && open(row);
    final sent = <int>{};
    final along = <int>{};
    final held = <PreparedHeld>[];
    bool stays(PreparedDifference need) =>
        need.part.alone ||
        refused.contains(need.part) ||
        !places.contains(need.place) ||
        !open(need);
    for (final row in rows.where(chosen)) {
      final needs = [
        for (final id in row.needs)
          if (byId[id] case final need? when !chosen(need)) need,
      ];
      if (needs.where(stays).firstOrNull case final missing?) {
        held.add((
          row: row,
          needs: missing,
          why: open(missing) ? PreparedHold.unchosen : PreparedHold.protected,
        ));
        continue;
      }
      sent.add(row.id);
      along.addAll(needs.map((need) => need.id));
    }
    return PreparedChoice(
      rows: [
        for (final row in rows)
          if (sent.contains(row.id) || along.contains(row.id)) row,
      ],
      effects: [
        if (parts.contains(PreparedPart.effects))
          for (final row in effects)
            if (slots.contains(row.slot) && !row.reaches.any(closed.contains))
              row.slot,
      ],
      along: [
        for (final row in rows)
          if (along.contains(row.id)) row,
      ],
      held: held,
      kept: [
        for (final row in rows)
          if (wanted(row) && !open(row)) row,
      ],
      closed: closed,
    );
  }
}

/// What the mixer did with a show.
class PreparedOutcome {
  final int review;
  final int arrived, total;

  /// What did not arrive, under each reason. What was never tried is only in
  /// [untried].
  final Map<String, List<String>> missing;
  final int untried;

  /// Why not everything was sent.
  final String? message;

  /// Strips that somebody else held.
  final int overrode;

  /// It brings back what a show had replaced.
  final bool undone;
  final bool canUndo;
  const PreparedOutcome({
    required this.review,
    required this.arrived,
    required this.total,
    required this.missing,
    required this.untried,
    required this.message,
    required this.overrode,
    required this.undone,
    required this.canUndo,
  });
}

/// How far a send is.
typedef PreparedProgress = void Function(int done, int total);

/// What taking a show from the mixer gave. [taken] is false where an earlier
/// show would be lost.
typedef PreparedTaken = ({
  bool taken,
  String label,
  int edits,
  int values,
  int missing,
});

/// Shows made without a mixer. Implemented by the store over the engine.
abstract interface class PreparedShowStore implements Listenable {
  /// The connected mixer takes a show.
  bool get canPrepareMixer;

  /// Why nothing can be put on it now.
  String? get preparedHeld;

  /// Another value for another connection.
  Object get preparedSession;

  /// The kind of the connected mixer, as in [PreparedModel.driver].
  String get preparedDriver;
  Future<List<PreparedModel>> preparedModels();
  Future<List<PreparedModel>> discardPrepared(PreparedModel show);
  Future<PreparedTaken> takeShow({bool replace = false});

  /// With [whole] also what was taken and never changed. The answer names what
  /// changes one of the [protected] strips.
  Future<PreparedReview> comparePrepared(
    PreparedModel show, {
    bool whole = false,
    List<String> protected = const [],
  });
  Future<PreparedOutcome> putPrepared(
    PreparedReview review,
    PreparedChoice choice,
    PreparedProgress progress,
  );

  /// How many strips of [choice] somebody else holds.
  int preparedLocks(PreparedReview review, PreparedChoice choice);

  /// The last show that was put on this mixer, while it can be taken back.
  int? get preparedUndo;

  /// What [undoPrepared] brings back, as the differences to what is there now.
  Future<PreparedReview> preparedBack();
  Future<PreparedOutcome> undoPrepared(int review, PreparedProgress progress);

  /// End what is being read or sent. The answer to that says how far it came.
  void stopPrepared();

  /// Have the open show written to its file now.
  void savePrepared();
}
