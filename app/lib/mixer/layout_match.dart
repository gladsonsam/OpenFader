import 'custom_buttons.dart';
import 'mixer_layers.dart';
import 'mixer_setup.dart';
import 'page_fit.dart' show PageSize;
import 'page_layout.dart';
import 'strip_layout.dart';
import 'surface_layout.dart';

/// Spaces and case do not count in a name.
String _fold(String text) => text.toLowerCase().replaceAll(RegExp(r'\s+'), '');

/// The family and the number of a key such as `ch/05`. One without a number is
/// the only one of its family.
(String, int) _ofKey(String key) {
  final slash = key.lastIndexOf('/');
  final number = slash < 0 ? null : int.tryParse(key.substring(slash + 1));
  return number == null ? (key, 1) : (key.substring(0, slash), number);
}

/// A strip, a mix or an effect of a mixer, to find its partner on another.
class LayoutPart {
  /// What the mixer says it is, and what it calls its family.
  final String kind, word;
  final int number;

  /// Empty for one without a name of its own.
  final String name;
  const LayoutPart._(this.kind, this.word, this.number, this.name);

  factory LayoutPart(String kind, String word, int number, String name) {
    final whole = _fold(word), short = whole.replaceFirst('return', '');
    final family = short.isEmpty ? whole : short;
    final numbered = {
      for (final family in [whole, short, _fold(kind)])
        for (final digits in ['$number', '$number'.padLeft(2, '0')])
          '$family$digits',
      whole,
    };
    return LayoutPart._(
      kind,
      family,
      number,
      numbered.contains(_fold(name)) ? '' : name.trim(),
    );
  }

  static const _outputs = {
    'bus',
    'fxsnd',
    'mtx',
    'main',
    'dca',
    'subgroup',
    'effect',
    'tap',
  };

  /// A name only counts among inputs, or among one kind of output.
  String get _group => _outputs.contains(kind) ? kind : 'input';
  (String, String)? get _called => name.isEmpty ? null : (_group, _fold(name));

  List<Object> toJson() => [kind, word, number, name];

  static LayoutPart? decode(Object? data) => switch (data) {
    [
      final String kind,
      final String word,
      final int number,
      final String name,
      ...,
    ] =>
      LayoutPart._(kind, word, number, name),
    _ => null,
  };
}

/// What the mixer has that a layout was made on. It says which type of mixer
/// it is and what its channels are called, not which one it is or where.
class LayoutPlace {
  final String driver, model;

  /// The key of the main strip.
  final String main;
  final Map<String, LayoutPart> parts;
  const LayoutPlace(this.driver, this.model, this.main, this.parts);

  Map<String, Object> toJson() => {
    'driver': driver,
    'model': model,
    'main': main,
    'parts': parts,
  };

  static LayoutPlace? decode(Object? data) => switch (data) {
    {
      'driver': final String driver,
      'model': final String model,
      'main': final String main,
      'parts': final Map parts,
    } =>
      LayoutPlace(driver, model, main, {
        for (final MapEntry(:key, :value) in parts.entries)
          if (key is String) key: ?LayoutPart.decode(value),
      }),
    _ => null,
  };

  /// After the pages of a shared text. An earlier version skips it.
  static LayoutPlace? ofPages(Object? list) => list is! List
      ? null
      : list
            .map((row) => row is Map ? decode(row['from']) : null)
            .nonNulls
            .firstOrNull;
}

/// The mixer that is open, for a layout that comes to it.
class LayoutHere extends LayoutPlace {
  /// Also those without a connector.
  final Set<String> strips;

  /// The ID of each mix by its key.
  final Map<String, String> mixes;

  /// The mixes a strip can show a send to.
  final Set<String> sends;

  /// What a button for a part is called.
  final Map<String, String> titles;
  final int muteGroups;

  /// False while the effects cannot be told.
  final bool effects;
  const LayoutHere(
    super.driver,
    super.model,
    super.main,
    super.parts, {
    required this.strips,
    required this.mixes,
    required this.sends,
    required this.titles,
    required this.muteGroups,
    required this.effects,
  });

  /// The key of a mix by its ID.
  static String mixKey(String id, String main) {
    if (id == 'main') return main;
    if (id.startsWith('send:')) return id.substring('send:'.length);
    final match = RegExp(r'^(bus|subgroup)(\d+)$').firstMatch(id);
    if (match == null) return id;
    final number = int.parse(match[2]!) + 1;
    return '${match[1]}/${number.toString().padLeft(2, '0')}';
  }
}

/// A layout that was made to fit the mixer that is open.
class LayoutFit {
  final MixerSetup setup;

  /// How many parts have another one here, and how it was found.
  final int byName, byNumber;

  /// What is left out.
  final int strips, buttons, steps, mixes;
  const LayoutFit._(
    this.setup,
    this.byName,
    this.byNumber,
    this.strips,
    this.buttons,
    this.steps,
    this.mixes,
  );

  /// [from] is the mixer it was made on. An older layout does not say.
  factory LayoutFit(MixerSetup setup, LayoutPlace? from, LayoutHere here) {
    // Only what the layout has looks for a partner.
    final used = _Fitter(from, here, null)..setup(setup);
    final match = _match(used.used, from, here);
    final fitter = _Fitter(from, here, match.to);
    final fit = fitter.setup(setup);
    return LayoutFit._(
      fit,
      match.byName.difference(fitter.strips).length,
      match.byNumber.difference(fitter.strips).length,
      fitter.strips.length,
      fitter.buttons,
      fitter.steps,
      fitter.mixes.length,
    );
  }

  /// What this mixer does not have, or null.
  String? get left {
    String count(int n, String one, String many) => '$n ${n == 1 ? one : many}';
    final parts = [
      if (strips > 0) count(strips, 'strip', 'strips'),
      if (buttons > 0) count(buttons, 'button', 'buttons'),
      if (steps > 0) count(steps, 'button step', 'button steps'),
      if (mixes > 0) count(mixes, 'mix', 'mixes'),
    ];
    if (parts.isEmpty) return null;
    final last = parts.removeLast();
    return '${parts.isEmpty ? last : '${parts.join(', ')} and $last'}'
        ' left out: not on this mixer.';
  }

  /// What to say before it is used, or null when all of it is here as it was.
  String? get note {
    final matched = [
      if (byName > 0) '$byName by name',
      if (byNumber > 0) '$byNumber by number',
    ];
    final text = [
      if (matched.isNotEmpty) 'Matched ${matched.join(' and ')}.',
      ?left,
    ];
    return text.isEmpty ? null : text.join(' ');
  }
}

/// Finds the partner of each of [used], and never gives one to two of them.
({Map<String, String> to, Set<String> byName, Set<String> byNumber}) _match(
  Set<String> used,
  LayoutPlace? from,
  LayoutHere here,
) {
  final to = <String, String>{}, taken = <String>{};
  void give(String key, String partner) {
    to[key] = partner;
    taken.add(partner);
  }

  if (from == null || from.driver == here.driver) {
    for (final key in used) {
      if (here.strips.contains(key) || here.parts.containsKey(key)) {
        give(key, key);
      }
    }
  }

  Map<(String, String), List<String>> named(LayoutPlace place) {
    final keys = <(String, String), List<String>>{};
    for (final MapEntry(:key, :value) in place.parts.entries) {
      if (value._called case final called?) (keys[called] ??= []).add(key);
    }
    return keys;
  }

  final byName = <String>{}, byNumber = <String>{};
  if (from != null) {
    final there = named(from), names = named(here);
    for (final key in used) {
      final called = from.parts[key]?._called;
      if (to.containsKey(key) || called == null) continue;
      if (there[called]!.length != 1) continue;
      if (names[called] case [final at] when !taken.contains(at)) {
        give(key, at);
        byName.add(key);
      }
    }
  }

  Map<String, Set<String>> families(LayoutPlace place) {
    final words = <String, Set<String>>{};
    for (final part in place.parts.values) {
      (words[part.kind] ??= {}).add(part.word);
    }
    return words;
  }

  final kindsThere = from == null ? null : families(from);
  final kinds = families(here);
  bool partner(String key, LayoutPart? part, MapEntry<String, LayoutPart> at) {
    // An older layout has only the keys.
    if (part == null) return _ofKey(key) == _ofKey(at.key);
    final other = at.value;
    if (part.number != other.number || part._group != other._group) {
      return false;
    }
    // Two families of a kind, such as aux inputs and effect returns, are told
    // apart by their names.
    return part.word == other.word ||
        part.kind == other.kind &&
            kindsThere![part.kind]!.length == 1 &&
            kinds[part.kind]!.length == 1;
  }

  for (final key in used) {
    if (to.containsKey(key)) continue;
    final part = from?.parts[key];
    final found = [
      for (final at in here.parts.entries)
        if (partner(key, part, at)) at.key,
    ];
    final at = found.contains(key)
        ? key
        : found.length == 1
        ? found.single
        : null;
    if (at == null || taken.contains(at)) continue;
    give(key, at);
    byNumber.add(key);
  }
  return (to: to, byName: byName, byNumber: byNumber);
}

/// Goes through a layout and puts the partner in place of each key.
class _Fitter {
  final LayoutPlace? from;
  final LayoutHere here;

  /// Null only collects what is [used].
  final Map<String, String>? to;
  _Fitter(this.from, this.here, this.to);

  final used = <String>{};
  final strips = <String>{}, mixes = <String>{};
  int buttons = 0, steps = 0;

  bool get _same => from == null || from!.driver == here.driver;

  /// The page is for every mixer, so it keeps what another one may have.
  bool _keep = false;

  String? _at(String key) {
    final to = this.to;
    if (to != null) return to[key];
    used.add(key);
    return key;
  }

  String _main(String key) => key == 'main' ? from?.main ?? here.main : key;

  String? _strip(String key) {
    if (key == 'main' && _same) return key;
    final at = _at(_main(key));
    return to == null || here.strips.contains(at) || at == here.main
        ? at
        : null;
  }

  String? _mix(String key) {
    if (key == 'main' && _same) return key;
    final at = _at(_main(key));
    return to == null || here.mixes.containsKey(at) || here.sends.contains(at)
        ? at
        : null;
  }

  String? _mixId(String id) {
    if (to != null && _same && here.mixes.containsValue(id)) return id;
    final at = _at(LayoutHere.mixKey(id, from?.main ?? here.main));
    return to == null ? id : here.mixes[at];
  }

  ButtonAction? _step(ButtonAction step) {
    ButtonAction? on(String? target, [String? key]) => target == null
        ? null
        : target == step.target
        ? step
        : ButtonAction(
            step.kind,
            target,
            here.titles[key ?? target] ?? step.name,
            to: step.to,
            ask: step.ask,
            level: step.level,
            mix: step.mix,
          );
    switch (step.kind) {
      case ButtonKind.mute || ButtonKind.solo:
        return on(_strip(step.target));
      case ButtonKind.level:
        final strip = _strip(step.target);
        final send = step.mix;
        final mix = send == null ? null : _mix(send);
        if (strip == null || send != null && mix == null) return null;
        return strip == step.target && mix == send
            ? step
            : ButtonAction(
                step.kind,
                strip,
                [
                  here.titles[strip] ?? step.name.split(' · ').first,
                  if (mix != null) here.titles[mix] ?? mix,
                ].join(' · '),
                to: step.to,
                ask: step.ask,
                level: step.level,
                mix: mix,
                fade: step.fade,
              );
      case ButtonKind.muteGroup:
        final group = int.tryParse(step.target) ?? -1;
        return group >= 0 && group < here.muteGroups ? step : null;
      case ButtonKind.mix:
        final id = _mixId(step.target);
        return on(id, id == null ? null : LayoutHere.mixKey(id, here.main));
      case ButtonKind.effect || ButtonKind.tap:
        // What cannot be told now stays. The button itself says what is wrong.
        if (!here.effects) return step;
        final prefix = '${step.kind.name}:';
        final at = _at('$prefix${step.target}');
        return on(at?.substring(prefix.length), at);
      case ButtonKind.scene || ButtonKind.sceneStep || ButtonKind.snapshot:
        // Another one can have this name or number here.
        return _same ? step : step.withAsk(true);
      case ButtonKind.page ||
          ButtonKind.recorder ||
          ButtonKind.undo:
        return step;
    }
  }

  CustomButton? _button(CustomButton button) {
    var fit = [for (final step in button.actions) ?_step(step)];
    final lost = button.actions.length - fit.length;
    // What is left of a list still switches on, and not to and fro.
    if (lost > 0 && !button.switches) {
      fit = [for (final step in fit) step.asStep];
    }
    // A single step always switches to and fro, which is not what this did.
    final gone =
        fit.isEmpty || lost > 0 && fit.length == 1 && fit[0].to != null;
    if (gone) {
      buttons++;
    } else {
      steps += lost;
    }
    if (lost > 0 && _keep) return button;
    return gone ? null : button.copyWith(actions: fit);
  }

  List<CustomButton> _buttons(List<CustomButton> all) => [
    for (final button in all) ?_button(button),
  ];

  PagePiece? _piece(PagePiece piece) {
    var lost = false;
    final mix = piece.mix.isEmpty ? '' : _mix(piece.mix);
    if (mix == null) {
      mixes.add(piece.mix);
      lost = true;
    }
    String? strip(String key) {
      final at = _strip(key);
      if (at == null) {
        strips.add(key);
        lost = true;
      }
      return at;
    }

    final on = piece.strip == null ? null : strip(piece.strip!);
    final whole = !lost;
    final members = [for (final key in piece.members) ?strip(key)];
    final button = piece.button == null ? null : _button(piece.button!);
    final actions = <LayerTarget>[
      for (final step in piece.actions)
        // The same place on the fader is another level on another mixer.
        if (step.field == LayerField.mute || _same)
          if (_strip(step.strip) case final at?)
            (strip: at, field: step.field, target: step.target),
    ];
    final less = piece.actions.length - actions.length;
    if (less > 0) {
      lost = true;
      actions.isEmpty ? buttons++ : steps += less;
    }
    if (lost && _keep) return piece;
    if (!whole ||
        members.isEmpty != piece.members.isEmpty ||
        actions.isEmpty != piece.actions.isEmpty ||
        (button == null) != (piece.button == null)) {
      return null;
    }
    final next = PagePiece(
      control: piece.control,
      mix: mix!,
      strip: on,
      caption: piece.caption,
      actions: actions,
      button: button,
      members: members,
      screen: piece.screen,
      x: piece.x,
      y: piece.y,
      width: piece.width,
      height: piece.height,
    );
    // Some pieces are only for one main mix.
    if (piece.valid && !next.valid) {
      mixes.add(piece.mix);
      return null;
    }
    return next;
  }

  PageLayout _arranged(PageLayout layout) {
    List<PagePiece> fit(List<PagePiece> tiles) => [
      for (final tile in tiles) ?_piece(tile),
    ];
    final tiles = fit(layout.tiles);
    // The other sizes show the same pieces.
    final sizes = _uncounted(
      () => <PageSize, List<PagePiece>>{
        for (final MapEntry(:key, :value) in layout.sizes.entries)
          key: fit(value),
      },
    );
    return PageLayout(
      tiles,
      main: layout.main,
      madeOn: layout.madeOn,
      sizes: sizes,
    );
  }

  T _uncounted<T>(T Function() run) {
    final before = (buttons, steps, {...strips}, {...mixes});
    final result = run();
    buttons = before.$1;
    steps = before.$2;
    strips
      ..clear()
      ..addAll(before.$3);
    mixes
      ..clear()
      ..addAll(before.$4);
    return result;
  }

  Map<StripKind, StripLayout> _rows(Map<StripKind, StripLayout> rows) => {
    for (final MapEntry(:key, :value) in rows.entries) key: _sends(value),
  };

  StripLayout _sends(StripLayout layout) {
    if (layout.sends.isEmpty) return layout;
    final fit = <String>[];
    for (final key in layout.sends) {
      final at = _mix(key);
      if (at == null && layout.shows(StripElement.sends)) mixes.add(key);
      if (at ?? (_same ? key : null) case final key?) fit.add(key);
    }
    final next = layout.copyWith(sends: fit);
    // An empty row would show the first mix.
    return fit.isEmpty ? next.withVisibility(StripElement.sends, false) : next;
  }

  MixerLayer _page(MixerLayer page) {
    _keep = page.scope == null && _same;
    final keys = <String>{};
    for (final key in page.channelKeys) {
      final at = key == 'main' || isSpace(key) ? key : _strip(key);
      if (at == null) strips.add(key);
      if (at ?? (_keep ? key : null) case final key?) keys.add(key);
    }
    final fit = <String, List<CustomButton>>{};
    for (final MapEntry(:key, :value) in page.buttons.entries) {
      final at = key == pageButtons || key == 'main' || key == 'master'
          ? key
          : _strip(key);
      if (at == null) {
        buttons += value.length;
        if (_keep) fit[key] = value;
      } else if (_buttons(value) case final buttons when buttons.isNotEmpty) {
        fit[at] = buttons;
      }
    }
    final next = page.copyWith(
      channelKeys: [...keys],
      buttons: fit,
      strips: _rows(page.strips),
      channelStrips: {
        for (final MapEntry(:key, :value) in page.channelStrips.entries)
          ?(_strip(key) ?? (_keep ? key : null)): _sends(value),
      },
      arrangements: {
        for (final MapEntry(:key, :value) in page.arrangements.entries)
          key: _arranged(value),
      },
    );
    _keep = false;
    return next;
  }

  SurfaceLayout _surface(SurfaceLayout surface) {
    String? strip(String key) => _strip(key) ?? (_same ? key : null);
    String? mix(String id) => _mixId(id) ?? (_same ? id : null);
    final pins = <String>[];
    for (final key in surface.pins) {
      final at = strip(key);
      at == null ? strips.add(key) : pins.add(at);
    }
    return surface.copyWith(
      pins: pins,
      buttons: _buttons(surface.buttons),
      unseen: {
        for (final MapEntry(:key, :value) in surface.unseen.entries)
          ?mix(key): [for (final key in value) ?strip(key)],
      },
      me: {
        for (final MapEntry(:key, :value) in surface.me.entries)
          // Empty is for none of the channels.
          ?mix(key): ?(value.isEmpty ? '' : strip(value)),
      },
    );
  }

  MixerSetup setup(MixerSetup setup) => setup.copyWith(
    strips: _rows(setup.strips),
    pages: [for (final page in setup.pages) _page(page)],
    surfaces: {
      for (final MapEntry(:key, :value) in setup.surfaces.entries)
        key: _surface(value),
    },
    // These are not on the mixer now.
    saved: _uncounted(
      () => {
        for (final MapEntry(:key, :value) in setup.saved.entries)
          key: [
            for (final saved in value)
              SavedSurface(
                saved.name,
                _surface(saved.surface),
                _rows(saved.strips),
              ),
          ],
      },
    ),
    looks: _uncounted(
      () => {
        for (final MapEntry(:key, :value) in setup.looks.entries)
          key: [
            for (final look in value)
              SavedStrips(look.name, _rows(look.strips)),
          ],
      },
    ),
  );
}
