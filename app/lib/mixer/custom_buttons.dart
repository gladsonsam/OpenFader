import 'package:flutter/foundation.dart' show Listenable, listEquals;

import 'store.dart' show MixerActionReview;

/// What a button that someone added can do.
enum ButtonKind {
  mute('Mute', switches: true),
  solo('Solo', switches: true),
  muteGroup('Mute group', switches: true),
  effect('Effect', switches: true),
  tap('Tap tempo'),
  page('Page'),
  mix('Mix'),
  scene('Scene', recalls: true),

  /// To the scene after or before the last one of the open show.
  sceneStep('Show', recalls: true),
  snapshot('Snapshot', recalls: true),

  /// Takes back the last change that was made on this device.
  undo('Undo');

  final String label;

  /// Has an on and an off, so it can also act only while it is held.
  final bool switches;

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

  /// What it switches to. Null switches to the other side each time, which only
  /// a button with one step can do.
  final bool? to;

  /// A recall asks before it starts.
  final bool ask;
  const ButtonAction(
    this.kind,
    this.target,
    this.name, {
    this.to,
    this.ask = true,
  });

  /// The same as one of several steps.
  ButtonAction get asStep => kind.switches && to == null ? withTo(true) : this;
  ButtonAction withTo(bool? to) =>
      ButtonAction(kind, target, name, to: to, ask: ask);
  ButtonAction withAsk(bool ask) =>
      ButtonAction(kind, target, name, to: to, ask: ask);

  static ButtonAction? decode(Object? data) {
    if (data is! Map) return null;
    final kind = ButtonKind.values
        .where((kind) => kind.name == data['do'])
        .firstOrNull;
    final target = data['on'], name = data['name'];
    if (kind == null || target is! String || target.isEmpty) return null;
    final to = data['to'];
    return ButtonAction(
      kind,
      target,
      name is String ? name : target,
      to: kind.switches && to is bool ? to : null,
      ask: !kind.recalls || data['ask'] != false,
    );
  }

  Map<String, Object> toJson() => {
    'do': kind.name,
    'on': target,
    'name': name,
    'to': ?to,
    if (!ask) 'ask': false,
  };

  @override
  bool operator ==(Object other) =>
      other is ButtonAction &&
      kind == other.kind &&
      target == other.target &&
      name == other.name &&
      to == other.to &&
      ask == other.ask;

  @override
  int get hashCode => Object.hash(kind, target, name, to, ask);
}

class CustomButton {
  final String id;

  /// Never empty. Several are done one after the other.
  final List<ButtonAction> actions;

  /// Null shows what it does.
  final String? name;

  /// Acts while it is held and goes back when it is let go.
  final bool hold;
  const CustomButton(this.id, this.actions, {this.hold = false, this.name});

  static const mostSteps = 12;
  bool get many => actions.length > 1;

  ButtonAction get action => actions.first;

  static String newId() => 'button_${DateTime.now().microsecondsSinceEpoch}';

  /// What it is called, or the names of what it acts on.
  String get title =>
      name ?? {for (final action in actions) action.name}.join(', ');

  CustomButton copyWith({
    List<ButtonAction>? actions,
    bool? hold,
    String? name,
  }) => CustomButton(
    id,
    actions ?? this.actions,
    hold: hold ?? this.hold,
    name: name ?? this.name,
  );

  Map<String, Object> toJson() => {
    'id': id,
    'actions': [for (final action in actions) action.toJson()],
    if (hold) 'hold': true,
    'name': ?name,
  };

  /// Skips what cannot be read, so one button never loses the rest.
  static List<CustomButton> decodeAll(Object? data) {
    final seen = <String>{};
    return List.unmodifiable([
      if (data is List)
        for (final entry in data.whereType<Map>())
          if (entry case {'id': final String id, 'actions': final List list})
            if ([for (final action in list) ?ButtonAction.decode(action)]
                case final actions when actions.isNotEmpty && seen.add(id))
              CustomButton(
                id,
                // Several steps never switch to and fro.
                actions.length == 1
                    ? [actions.single.withTo(null)]
                    : [
                        for (final action in actions.take(mostSteps))
                          action.asStep,
                      ],
                hold: entry['hold'] == true && actions.length == 1,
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
            ? ButtonAction(
                action.kind,
                moved[action.target]!,
                action.name,
                to: action.to,
                ask: action.ask,
              )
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

/// The effects, scenes and snapshots of the mixer that is connected.
abstract interface class ButtonTargets {
  Listenable get changes;
  List<ButtonTarget> get targets;
}
