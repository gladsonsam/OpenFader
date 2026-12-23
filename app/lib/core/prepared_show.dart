import 'package:flutter/foundation.dart';

/// A model a show can be made for without a mixer, and what was done so far.
typedef PreparedModel = ({
  String driver,
  String model,
  String label,
  int edits,
  bool taken,
  bool open,
});

/// The parts of a show that go to a mixer together.
enum PreparedPart {
  names('Names and colors', usual: true),
  processing('EQ and dynamics', usual: true),
  sends('Sends', usual: true),
  effects('Effects', usual: true),
  levels('Channel levels and mutes'),
  main('Main level and mute'),
  preamp('Preamp gain and input'),
  other('Other settings');

  final String label;

  /// Chosen from the start. The others can be heard at once, or depend on
  /// what is plugged in.
  final bool usual;
  const PreparedPart(this.label, {this.usual = false});
}

/// One setting that the mixer has at another value than the show.
typedef PreparedDifference = ({
  PreparedPart part,
  String strip,
  String setting,
  String from,
  String to,
});

/// An effect slot with other contents than in the show.
typedef PreparedEffect = ({int slot, String from, String to, int values});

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

  /// The names of the strips in [rows], in their order.
  final Map<String, String> strips;
  const PreparedReview({
    required this.id,
    required this.label,
    required this.rows,
    required this.effects,
    required this.lacks,
    required this.same,
    required this.strips,
  });

  bool get empty => rows.isEmpty && effects.isEmpty;

  Set<PreparedPart> get parts => {
    for (final row in rows) row.part,
    if (effects.isNotEmpty) PreparedPart.effects,
  };

  /// How much is sent of [parts] on [strips].
  int count(Set<PreparedPart> parts, Set<String> strips) =>
      rows
          .where(
            (row) => parts.contains(row.part) && strips.contains(row.strip),
          )
          .length +
      (parts.contains(PreparedPart.effects) ? effects.length : 0);
}

/// What the mixer did with a show.
class PreparedOutcome {
  final int review;
  final int arrived;

  /// Each setting that did not arrive, with the reason.
  final List<String> missing;

  /// Why not everything was sent.
  final String? message;

  /// Strips that somebody else held.
  final int overrode;
  final bool canUndo;
  const PreparedOutcome({
    required this.review,
    required this.arrived,
    required this.missing,
    required this.message,
    required this.overrode,
    required this.canUndo,
  });
}

/// What taking a show from the mixer gave. [taken] is false where earlier
/// changes would be lost.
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

  /// With [whole] also what was taken and never changed.
  Future<PreparedReview> comparePrepared(
    PreparedModel show, {
    bool whole = false,
  });
  Future<PreparedOutcome> putPrepared(
    PreparedReview review,
    Set<PreparedPart> parts,
    Set<String> strips,
  );
  Future<PreparedOutcome> undoPrepared(int review);
}
