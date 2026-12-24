import 'package:flutter/foundation.dart' show Listenable, listEquals;

import 'store.dart' show MixerActionReview;

/// What a button that someone added can do.
enum ButtonKind {
  mute('Mute', switches: true),
  solo('Solo', switches: true),

  /// Sets a fader or a send.
  level('Level'),
  muteGroup('Mute group', switches: true),
  effect('Effect', switches: true),
  tap('Tap tempo'),
  page('Page'),
  mix('Mix'),
  scene('Scene', recalls: true),

  /// To the scene after or before the last one of the open show.
  sceneStep('Show', recalls: true),
  snapshot('Snapshot', recalls: true),
  recorder('Recorder'),

  /// Takes back the last change that was made on this device.
  undo('Undo');

  final String label;

  /// Has an on and an off, and switches between them.
  final bool switches;

  /// Can also act only while it is held.
  bool get holds => switches || this == level;

  /// Changes the whole mix.
  final bool recalls;
  const ButtonKind(this.label, {this.switches = false, this.recalls = false});
}

/// One thing a button does. [target] is the key the mixer, or the layout for a
/// page, has for it. [name] is what it was called when it was chosen, for when
/// the mixer does not have it.
class ButtonAction {
  final ButtonKind kind;
  final String target, name;

  /// What it always switches to, where someone chose that. Null goes along with
  /// its button, see [CustomButton.switches].
  final bool? to;

  /// A recall asks before it starts.
  final bool ask;

  /// Of a [ButtonKind.level], in dB.
  final double? level;

  /// The mix of a send, by the key the mixer has for it. Null is the fader of
  /// the strip itself.
  final String? mix;

  /// How many seconds the fader takes to [level], one of [fades]. Null goes
  /// there at once. A send always does.
  final int? fade;
  static const fades = [1, 2, 5, 10];
  const ButtonAction(
    this.kind,
    this.target,
    this.name, {
    this.to,
    this.ask = true,
    this.level,
    this.mix,
    this.fade,
  });

  /// One of several steps can always go to the same side.
  bool get sides =>
      kind.switches ||
      kind == ButtonKind.recorder &&
          (target == recorderRecord || target == recorderPlay);

  /// The same as one of several steps.
  ButtonAction get asStep => sides && to == null ? withTo(true) : this;
  ButtonAction withTo(bool? to) => _with(to: to, ask: ask);
  ButtonAction withAsk(bool ask) => _with(to: to, ask: ask);
  ButtonAction withTarget(String target) =>
      _with(target: target, to: to, ask: ask);
  ButtonAction withFade(int? fade) => ButtonAction(
    kind,
    target,
    name,
    to: to,
    ask: ask,
    level: level,
    mix: mix,
    fade: fade,
  );
  ButtonAction _with({String? target, required bool? to, required bool ask}) =>
      ButtonAction(
        kind,
        target ?? this.target,
        name,
        to: to,
        ask: ask,
        level: level,
        mix: mix,
        fade: fade,
      );

  /// Whether both work the same control.
  bool sameControl(ButtonAction other) =>
      kind == other.kind && target == other.target && mix == other.mix;

  static ButtonAction? decode(Object? data) {
    if (data is! Map) return null;
    final kind = ButtonKind.values
        .where((kind) => kind.name == data['do'])
        .firstOrNull;
    final target = data['on'], name = data['name'];
    if (kind == null || target is! String || target.isEmpty) return null;
    final to = data['to'], mix = data['mix'], fade = data['fade'];
    final level = switch (data['level']) {
      _ when kind != ButtonKind.level => null,
      'off' => double.negativeInfinity,
      final num db when db.isFinite => db.toDouble(),
      _ => null,
    };
    // A damaged send must not become the fader of the strip.
    if (kind == ButtonKind.level &&
        (level == null || mix != null && (mix is! String || mix.isEmpty))) {
      return null;
    }
    final action = ButtonAction(
      kind,
      target,
      name is String ? name : target,
      ask: !kind.recalls || data['ask'] != false,
      level: level,
      mix: kind == ButtonKind.level && mix is String ? mix : null,
      fade:
          kind == ButtonKind.level &&
              mix == null &&
              fade is int &&
              fades.contains(fade)
          ? fade
          : null,
    );
    return action.sides && to is bool ? action.withTo(to) : action;
  }

  Map<String, Object> toJson() => {
    'do': kind.name,
    'on': target,
    'name': name,
    'to': ?to,
    if (!ask) 'ask': false,
    if (level case final level?) 'level': level.isFinite ? level : 'off',
    'mix': ?mix,
    'fade': ?fade,
  };

  @override
  bool operator ==(Object other) =>
      other is ButtonAction &&
      kind == other.kind &&
      target == other.target &&
      name == other.name &&
      to == other.to &&
      ask == other.ask &&
      level == other.level &&
      mix == other.mix &&
      fade == other.fade;

  @override
  int get hashCode =>
      Object.hash(kind, target, name, to, ask, level, mix, fade);
}

class CustomButton {
  final String id;

  /// Never empty.
  final List<ButtonAction> actions;

  /// Null shows what it does.
  final String? name;

  /// Acts while it is held and goes back when it is let go.
  final bool hold;
  const CustomButton(this.id, this.actions, {this.hold = false, this.name});

  static const mostSteps = 12;

  /// Kinds that came after the first version with buttons.
  static const _later = {ButtonKind.level, ButtonKind.recorder};
  bool get many => actions.length > 1;

  ButtonAction get action => actions.first;

  /// Whether it goes to and fro: all on, or else all off. One step of another
  /// kind, or one that always goes to the same side, makes it a list that is
  /// done in order.
  bool get switches => _switches(actions);
  static bool _switches(List<ButtonAction> actions) => actions.every(
    (action) =>
        action.kind.switches && (actions.length == 1 || action.to == null),
  );

  /// Whether these can last as long as a button is held. With a level among
  /// them every step has its side, so nothing goes to and fro.
  static bool _holds(List<ButtonAction> actions) =>
      _switches(actions) ||
      actions.every((action) => action.kind.holds) &&
          actions.any((action) => !action.kind.switches);

  /// What a tap does. In a list a step without a choice switches on.
  List<ButtonAction> get steps => switches || !many
      ? actions
      : [for (final action in actions) action.asStep];

  /// The same for every step, or null to switch to and fro.
  CustomButton always(bool? to, {bool hold = false}) => copyWith(
    actions: [
      for (final action in actions)
        action.kind.switches ? action.withTo(to) : action,
    ],
    hold: hold,
  );

  static String newId() => 'button_${DateTime.now().microsecondsSinceEpoch}';

  /// What it is called, or the names of what it acts on.
  String get title =>
      name ?? {for (final action in actions) action.name}.join(', ');

  CustomButton copyWith({
    List<ButtonAction>? actions,
    bool? hold,
    String? name,
  }) {
    final next = actions ?? this.actions;
    final holds = (hold ?? this.hold) && _holds(next);
    return CustomButton(
      id,
      // Held, a level is there at once.
      holds ? [for (final action in next) action.withFade(null)] : next,
      hold: holds,
      name: name ?? this.name,
    );
  }

  Map<String, Object> toJson() => {
    'id': id,
    // A version that does not know one of the steps would do the others, and a
    // step that is left alone goes to and fro. Under this name it leaves out
    // the whole button.
    actions.any((action) => _later.contains(action.kind))
            ? 'steps'
            : 'actions': [
      for (final action in actions) action.toJson(),
    ],
    // Without this an "on" comes from before there was a choice.
    if (many && actions.any((action) => action.to != null)) 'chosen': true,
    if (hold) 'hold': true,
    'name': ?name,
  };

  /// Skips what cannot be read, so one button never loses the rest.
  static List<CustomButton> decodeAll(Object? data) {
    final seen = <String>{};
    return List.unmodifiable([
      if (data is List)
        for (final entry in data.whereType<Map>())
          if ((entry['id'], entry['steps'] ?? entry['actions'])
              case (final String id, final List list))
            if ([for (final action in list) ?ButtonAction.decode(action)]
                case final actions
                when actions.isNotEmpty &&
                    (entry['steps'] == null || actions.length == list.length) &&
                    seen.add(id))
              CustomButton(
                id,
                actions.length == 1
                    ? [actions.single.withTo(null)]
                    : [
                        for (final action in actions.take(mostSteps))
                          entry['chosen'] != true && action.to == true
                              ? action.withTo(null)
                              : action,
                      ],
                hold:
                    entry['hold'] == true &&
                    (actions.length == 1
                        ? actions.single.kind.holds
                        : _holds(actions)),
                name: switch (entry['name']) {
                  final String name when name.trim().isNotEmpty => name,
                  _ => null,
                },
              ),
    ]);
  }

  /// The same button for a page that has another key now.
  CustomButton withPageKeys(Map<String, String> moved) => copyWith(
    actions: [
      for (final action in actions)
        action.kind == ButtonKind.page && moved.containsKey(action.target)
            ? action.withTarget(moved[action.target]!)
            : action,
    ],
  );

  @override
  bool operator ==(Object other) =>
      other is CustomButton &&
      id == other.id &&
      hold == other.hold &&
      name == other.name &&
      listEquals(actions, other.actions);

  @override
  int get hashCode => Object.hash(id, hold, name, Object.hashAll(actions));
}

/// The buttons of a page: under the key of a strip, or under [pageButtons].
typedef PageButtons = Map<String, List<CustomButton>>;
const pageButtons = '';

PageButtons pageButtonsFromJson(Object? json) => {
  if (json is Map)
    for (final MapEntry(:key, :value) in json.entries)
      if (CustomButton.decodeAll(value) case final buttons
          when key is String && buttons.isNotEmpty)
        key: buttons,
};

/// Where a button is: in the sidebar, or on the page under [strip].
typedef ButtonPlace = ({bool sidebar, String strip});
const ButtonPlace sidebarPlace = (sidebar: true, strip: pageButtons);
const ButtonPlace pagePlace = (sidebar: false, strip: pageButtons);

/// Something outside the strips that a button can act on.
class ButtonTarget {
  final ButtonKind kind;
  final String key, name;

  /// The words on the button: what it does, and where. Without them it shows
  /// its kind and [name].
  final String? label, place;

  /// On silences something.
  final bool mutes;

  /// What the mixer reports. Null has no on and off, or is not known.
  final bool? on;

  /// Why it cannot be used now.
  final String? reason;

  /// Has to be confirmed before anything is sent.
  final MixerActionReview? review;

  /// Ends when what [review] confirmed is done, with what went wrong.
  final Future<String?> Function()? result;

  /// Returns what went wrong.
  final Future<String?> Function()? act;
  const ButtonTarget(
    this.kind,
    this.key,
    this.name, {
    this.label,
    this.place,
    this.mutes = false,
    this.on,
    this.reason,
    this.review,
    this.result,
    this.act,
  });
}

/// The two targets of [ButtonKind.sceneStep].
const stepNext = 'next', stepPrevious = 'previous';

/// The targets of [ButtonKind.recorder].
const recorderRecord = 'record',
    recorderPlay = 'play',
    recorderStop = 'stop',
    recorderMarker = 'marker',
    recorderPrevious = 'previous',
    recorderNext = 'next';

/// The effects, scenes and snapshots of the mixer that is connected, and the
/// recorder.
abstract interface class ButtonTargets {
  Listenable get changes;
  List<ButtonTarget> get targets;
}
