import 'package:flutter/foundation.dart' show Listenable, listEquals, mapEquals;

abstract interface class SendTapStore implements Listenable {
  Future<SendTapMenu?> inspectSendTaps({SendTapMenu? refreshing});
  bool sendTapsCurrent(SendTapMenu menu);
  Future<SendTapReview> previewSendTaps(SendTapMenu menu, Set<String> selected, int tap);
  void clearSendTapReview(SendTapMenu menu);
  Future<void> applySendTaps(SendTapReview review);
  void stopSendTaps(SendTapReview review);
  void closeSendTaps(SendTapMenu menu);
}

class SendTapException implements Exception {
  final String message;
  final bool canRefresh;
  const SendTapException(this.message) : canRefresh = false;
  const SendTapException.reread(this.message) : canRefresh = true;
}

/// A linked input has one selector. Its controller is always first.
typedef SendTapInput = ({
  List<String> members,
  String label,
  int tap,
  String current,
  Object proof,
});

class SendTapMenu {
  final Object owner;
  final String destination, title;
  final List<String> outputs, strips;
  final Map<String, String> fields;
  final Map<int, String> choices;
  final List<SendTapInput> inputs;

  /// The mix stays open while its sends change.
  final bool live;

  /// Names of other mixes that always change with this one.
  final List<String> also;
  const SendTapMenu({
    required this.owner,
    required this.destination,
    required this.title,
    required this.outputs,
    required this.strips,
    required this.fields,
    required this.choices,
    required this.inputs,
    this.live = false,
    this.also = const [],
  });

  /// Where the mix is taken from now.
  String get present {
    final names = {for (final input in inputs) input.current};
    return names.length == 1 ? names.first : 'Mixed';
  }

  Iterable<SendTapInput> get editable => inputs.where((input) => choices.containsKey(input.tap));

  /// A fresh review may replace readings, never the reviewed participants.
  /// Check the full advertised strip list as well as visible linked rows.
  bool sameLayout(SendTapMenu next) =>
      owner == next.owner &&
      destination == next.destination &&
      live == next.live &&
      listEquals(also, next.also) &&
      listEquals(outputs, next.outputs) &&
      listEquals(strips, next.strips) &&
      mapEquals(fields, next.fields) &&
      mapEquals(choices, next.choices) &&
      inputs.length == next.inputs.length &&
      inputs.indexed.every((row) => listEquals(row.$2.members, next.inputs[row.$1].members));
}

class SendTapReview {
  final SendTapMenu menu;
  final List<SendTapInput> inputs;
  final int tap;

  /// Null for a mix that stays open.
  final bool? muted;
  final Map<String, String> blocked;
  final Future<void> expired;
  const SendTapReview._(this.menu, this.inputs, this.tap, this.muted, this.blocked, this.expired);

  List<String> get strips => [for (final input in inputs) ...input.members];
  bool changesInput(SendTapInput input) =>
      !blocked.containsKey(input.members.first) && input.tap != tap;
  int get changes => inputs.where(changesInput).length;
  bool get needsMute => changes > 0 && muted == false;

  factory SendTapReview.parse(
    SendTapMenu menu,
    List<SendTapInput> inputs,
    int tap,
    Map result,
    Future<void> expired,
  ) {
    const invalid = SendTapException('The review could not be read. Review again.');
    final plan = result['plan'];
    if (plan is! Map ||
        plan['tap'] is! int ||
        plan['tap'] != tap ||
        !menu.choices.containsKey(tap)) {
      throw invalid;
    }
    final target = plan['destination'], rows = plan['rows'];
    if (target is! Map ||
        target['key'] != menu.destination ||
        target['members'] is! List ||
        !listEquals<Object?>(target['members'] as List, menu.outputs) ||
        (menu.live ? target['muted'] != null : target['muted'] is! bool) ||
        target['stereo'] is! bool ||
        rows is! List ||
        result['changes'] is! int) {
      throw invalid;
    }
    var index = 0;
    final blocked = <String, String>{};
    for (final input in inputs) {
      final lead = input.members.first;
      for (final key in input.members) {
        if (index >= rows.length) throw invalid;
        final row = rows[index++];
        if (row is! Map ||
            row['key'] != key ||
            row['members'] is! List ||
            !listEquals<Object?>(row['members'] as List, input.members) ||
            row['tap'] is! int ||
            row['before'] is! Map ||
            row['before']['tap'] is! String) {
          throw invalid;
        }
        if (row['tap'] != input.tap ||
            (row['before']['tap'] as String).trim().toLowerCase() !=
                input.current.trim().toLowerCase()) {
          throw const SendTapException.reread('The mix changed. Review again.');
        }
        final reason = row['blocked'];
        if (key == lead && reason != null) {
          if (reason is! String || reason.trim().isEmpty) throw invalid;
          blocked[lead] = reason;
        }
        if (reason != blocked[lead]) throw invalid;
      }
    }
    final review = SendTapReview._(
      menu,
      List.unmodifiable(inputs),
      tap,
      target['muted'] as bool?,
      Map.unmodifiable(blocked),
      expired,
    );
    if (index != rows.length || result['changes'] != review.changes) {
      throw invalid;
    }
    return review;
  }

  /// Only a complete no-write rejection allows another read from Apply.
  /// A missing acknowledgement or even one mute attempt stays terminal.
  static bool refusedBeforeWrite(Map result) {
    final p = result['progress'];
    return result['status'] == 'rejected' &&
        p is Map &&
        p['attempted'] is int &&
        p['attempted'] == 0 &&
        p['confirmed'] is int &&
        p['confirmed'] == 0 &&
        p['mute_attempted'] == false &&
        p.containsKey('destination_muted') &&
        p['destination_muted'] == null &&
        p.containsKey('pending') &&
        p['pending'] == null &&
        p['readbacks'] is List &&
        (p['readbacks'] as List).isEmpty;
  }

  /// One write must be observed on every linked source and output leg.
  bool verified(Object? progress) {
    if (progress is! Map ||
        progress['attempted'] is! int ||
        progress['confirmed'] is! int ||
        progress['attempted'] != changes ||
        progress['confirmed'] != changes ||
        !progress.containsKey('pending') ||
        progress['pending'] != null ||
        progress['destination_muted'] != (menu.live ? null : true) ||
        progress['mute_attempted'] != needsMute) {
      return false;
    }
    final reads = progress['readbacks'];
    if (reads is! List) return false;
    final expected = {
      for (final input in inputs.where(changesInput))
        for (final key in input.members)
          for (final field in menu.fields.values) (key, field),
    };
    for (final read in reads) {
      if (read is! Map || read['value'] != tap || !expected.remove((read['key'], read['field']))) {
        return false;
      }
    }
    return changes > 0 && expected.isEmpty;
  }
}
