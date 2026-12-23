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
  levels('Channel levels and mutes', alone: true),
  main('Main level and mute', alone: true),
  preamp('Preamp gain and input', alone: true),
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
  String strip,
  String setting,
  String from,
  String to,

  /// The mixes a send goes to, by strip.
  List<String> into,

  /// The other differences without which this one means something else.
  List<int> needs,
});

/// An effect slot with other contents than in the show. [on] is set where the
/// effect gets heard, or is no longer heard. [strips] hold it as an insert.
typedef PreparedEffect = ({
  int slot,
  String from,
  String to,
  int values,
  bool? on,
  Set<String> strips,
});

/// What of a comparison goes to the mixer.
class PreparedChoice {
  /// All of it, with [along].
  final List<PreparedDifference> rows;
  final List<int> effects;

  /// From parts that were not chosen, because a chosen setting needs them.
  final List<PreparedDifference> along;

  /// Chosen, but not sent without the one it needs, which nobody chose.
  final List<({PreparedDifference row, PreparedDifference needs})> held;
  const PreparedChoice({
    required this.rows,
    required this.effects,
    required this.along,
    required this.held,
  });

  int get count => rows.length + effects.length;
}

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

  int count(PreparedPart part) => part == PreparedPart.effects
      ? effects.length
      : rows.where((row) => row.part == part).length;

  /// What is sent of [parts] on [strips], without sends into [closed] mixes.
  PreparedChoice choose({
    required Set<PreparedPart> parts,
    required Set<String> strips,
    required Set<int> slots,
    required Set<String> closed,
  }) {
    final byId = {for (final row in rows) row.id: row};
    bool open(PreparedDifference row) => !row.into.any(closed.contains);
    bool chosen(PreparedDifference row) =>
        parts.contains(row.part) && strips.contains(row.strip) && open(row);
    final sent = <int>{};
    final along = <int>{};
    final held = <({PreparedDifference row, PreparedDifference needs})>[];
    for (final row in rows.where(chosen)) {
      final needs = [
        for (final id in row.needs)
          if (byId[id] case final need? when !chosen(need)) need,
      ];
      final missing = needs
          .where((need) => need.part.alone || !open(need))
          .firstOrNull;
      if (missing != null) {
        held.add((row: row, needs: missing));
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
            if (slots.contains(row.slot)) row.slot,
      ],
      along: [
        for (final row in rows)
          if (along.contains(row.id)) row,
      ],
      held: held,
    );
  }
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
    PreparedChoice choice,
  );
  Future<PreparedOutcome> undoPrepared(int review);
}
