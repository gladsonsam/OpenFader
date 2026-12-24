// Monitor, talkback, oscillator and USB player, as far as the mixer has them.
import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../core/destination_controls.dart';
import '../core/monitor_page.dart';
import '../core/talkback_gesture.dart';
import '../mixer/components/talkback_key.dart';
import '../ui/console.dart';

/// Implemented by the shell over the live engine.
abstract interface class MonitorStore implements Listenable {
  List<MonitorPart> get monitor;
  List<MonitorPart> get talkback;
  List<MonitorPart> get oscillator;
  List<MonitorPart> get player;

  /// Why there are no parts at all.
  String get nothing;

  /// What was asked for, until the mixer reports it. Null when not read yet.
  double? value(DestinationControlVm control);

  /// Tells when only levels moved. The store itself then tells nothing.
  Listenable get levels;
  bool ready(DestinationControlVm control);

  /// Gives what went wrong. A later value for the same control replaces it.
  Future<String?> set(DestinationControlVm control, double value);

  /// Null for a part without a talk switch.
  Talkback? talk(MonitorPart part);

  /// Ends the talkback that this device switched on.
  void letGo();
  TalkbackModePreference get talkbackMode;
  Future<void> setTalkbackMode(TalkbackModePreference mode);

  bool get oscillatorRuns;
  Future<String?> stopOscillator();
}

class MonitorPage extends StatefulWidget {
  final MonitorStore store;
  const MonitorPage({super.key, required this.store});

  @override
  State<MonitorPage> createState() => _MonitorPageState();
}

class _MonitorPageState extends State<MonitorPage> {
  static const _columnWidth = 480.0;

  @override
  void dispose() {
    widget.store.letGo();
    super.dispose();
  }

  Widget _scrolled(BuildContext context, List<Widget> parts) =>
      ConsoleMoreBelow(
        surface: ConsolePalette.of(context).page,
        child: SingleChildScrollView(
          primary: false,
          padding: const EdgeInsets.symmetric(vertical: AppDesign.spaceMd),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            spacing: AppDesign.spaceMd,
            children: parts,
          ),
        ),
      );

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: widget.store,
    builder: (context, _) {
      final store = widget.store;
      final talkback = store.talkback;
      // What all talkbacks share comes first. A talkback whose switch did not
      // answer has no key, and is still one of its own.
      bool shares(MonitorPart part) => !part.latch && part.enable == null;
      final shared = talkback.where(shares).toList();
      final talks = [
        for (final part in talkback)
          if (store.talk(part) case final talk?) (part, talk),
      ];
      final latch = talks.any((talk) => talk.$1.latch);
      bool hasSettings(MonitorPart part) =>
          part.controls.any((control) => control != part.enable);
      // The only talkback has how its key works among its own settings.
      final alone =
          talkback.length == 1 && shared.isEmpty && hasSettings(talkback.first);
      final talkSettings = [
        if (!alone && (latch || shared.isNotEmpty))
          _Part(
            store: store,
            part: shared.firstOrNull,
            title: shared.firstOrNull?.name ?? 'Talkback',
            mode: latch,
          ),
        for (final part in shared.skip(1))
          _Part(store: store, part: part, title: part.name),
        for (final part in talkback)
          if (!shares(part) && hasSettings(part))
            _Part(
              store: store,
              part: part,
              title: part.name,
              mode: alone && latch,
              talkback: true,
            ),
      ];
      final groups = [
        [
          for (final part in store.monitor)
            _Part(store: store, part: part, title: part.name),
        ],
        talkSettings,
        [
          for (final part in store.oscillator)
            _Part(store: store, part: part, title: part.name, oscillator: true),
        ],
        [
          for (final part in store.player)
            _Part(store: store, part: part, title: part.name),
        ],
      ].where((group) => group.isNotEmpty).toList();
      if (groups.isEmpty && talks.isEmpty) {
        return ConsoleStatus(
          label: store.nothing,
          icon: Icons.headphones,
        );
      }
      return SafeArea(
        child: LayoutBuilder(
          builder: (context, view) {
            final room = view.maxWidth >= AppDesign.settingsSidebarBreakpoint
                ? 3
                : view.maxWidth >= AppDesign.narrowBreakpoint
                ? 2
                : 1;
            final columns = [
              for (final (index, group) in groups.indexed)
                if (index < room)
                  [
                    ...group,
                    if (index == room - 1)
                      for (final more in groups.skip(room)) ...more,
                  ],
            ];
            if (columns.isEmpty) columns.add(const []);
            // Under the settings of the talkback, or the last column.
            final talkColumn = math.min(
              math.max(0, groups.indexWhere((g) => identical(g, talkSettings))),
              columns.length - 1,
            );
            return Center(
              child: ConstrainedBox(
                constraints: BoxConstraints(
                  maxWidth:
                      columns.length * _columnWidth + 2 * AppDesign.spaceMd,
                ),
                child: Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: AppDesign.spaceMd,
                  ),
                  child: Row(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    spacing: AppDesign.spaceMd,
                    children: [
                      for (final (index, column) in columns.indexed)
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            children: [
                              Expanded(child: _scrolled(context, column)),
                              if (index == talkColumn && talks.isNotEmpty)
                                _TalkKeys(store: store, parts: talks),
                            ],
                          ),
                        ),
                    ],
                  ),
                ),
              ),
            );
          },
        ),
      );
    },
  );
}

enum _Shows { main, settings, destinations }

/// The settings of one part, in rows made from what the mixer says of them.
class _Part extends StatelessWidget {
  final MonitorStore store;
  final MonitorPart? part;
  final String title;

  /// With the choice of how the talk keys work.
  final bool mode;
  final bool oscillator;

  /// Has a talk key under the page.
  final bool talkback;

  /// Only the rest of it or its destinations, for a panel over the page.
  final _Shows shows;
  const _Part({
    required this.store,
    required this.part,
    required this.title,
    this.mode = false,
    this.oscillator = false,
    this.talkback = false,
    this.shows = _Shows.main,
  });

  static const _mostKeys = 4;

  /// What is set now and then opens over the page. It follows the part that
  /// the mixer reports.
  void _open(BuildContext context, String heading, _Shows shows) {
    final first = part?.controls.firstOrNull;
    MonitorPart? now() => first == null
        ? null
        : [
                ...store.monitor,
                ...store.talkback,
                ...store.oscillator,
                ...store.player,
              ]
              .where(
                (part) =>
                    part.controls.first.target == first.target &&
                    part.controls.first.surface == first.surface,
              )
              .firstOrNull;
    showConsoleDialog<void>(
      context,
      builder: (_) => ListenableBuilder(
        listenable: store,
        builder: (context, _) => ConsoleToolPanel(
          title: heading,
          children: [
            Flexible(
              child: SingleChildScrollView(
                child: _Part(
                  store: store,
                  part: now(),
                  title: title,
                  mode: mode,
                  oscillator: oscillator,
                  talkback: talkback,
                  shows: shows,
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }

  /// What the mixer reports of [control], in words.
  String _now(DestinationControlVm control) {
    final value = store.value(control);
    return control.numeric
        ? _text(control, value)
        : control.choices
                  .where((choice) => choice.value == value)
                  .firstOrNull
                  ?.label ??
              control.valueLabel ??
              '–';
  }

  /// Without the name of the part, which stands over it.
  String _label(DestinationControlVm control) {
    if (const {'enable', 'power'}.contains(control.id)) return 'On';
    final label = MonitorPart.labelOf(control);
    if (!label.toLowerCase().startsWith('${title.toLowerCase()} ')) {
      return label;
    }
    final rest = label.substring(title.length + 1);
    return rest[0].toUpperCase() + rest.substring(1);
  }

  @override
  Widget build(BuildContext context) {
    final part = this.part;
    final controls = part?.controls ?? const <DestinationControlVm>[];
    final destinations = [...?part?.destinations];
    final rest = [
      for (final control in controls)
        if (!destinations.contains(control) &&
            (!talkback || control.id != 'enable'))
          control,
    ];
    // The switch of the whole part stands beside its name.
    final power = rest
        .where(
          (control) =>
              const {'enable', 'power'}.contains(control.id) &&
              control.isOffOn &&
              !control.readOnly,
        )
        .firstOrNull;
    final switches = [
      for (final control in rest)
        if (control != power && control.isOffOn && !control.readOnly) control,
    ];
    final level = rest.where((control) => control.id == 'level').firstOrNull;
    final transport = rest
        .where((control) => control.id == 'transport')
        .firstOrNull;
    final others = [
      for (final control in rest)
        if (control != level &&
            control != transport &&
            control != power &&
            !switches.contains(control))
          control,
    ];
    Widget column(List<Widget> children) => Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceMd,
      children: children,
    );
    switch (shows) {
      case _Shows.settings:
        return column([
          if (mode) _mode(),
          if (switches.length > _mostKeys)
            _keys(context, switches.sublist(_mostKeys)),
          for (final control in others) _setting(context, control),
        ]);
      case _Shows.destinations:
        return _keys(context, destinations, small: true);
      case _Shows.main:
    }
    final targets = [
      for (final control in destinations)
        if (store.value(control) == 1) _label(control),
    ];
    // The source or the kind of signal says most of the rest.
    final telling = others
        .where((control) => !control.numeric && !control.readOnly)
        .firstOrNull;
    return ConsoleGroup(
      title: title,
      note: oscillator && part?.enable?.endsWithApp != true
          ? 'Keeps running after the app closes.'
          : null,
      end: power == null
          ? null
          : ConsoleSwitch(
              label: title,
              value: store.value(power) == 1,
              onChanged: _usable(power)
                  ? (on) => _set(context, power, on ? 1 : 0)
                  : null,
            ),
      rows: [
        if (destinations.isNotEmpty)
          ConsoleLinkRow(
            label: 'Send to',
            value: targets.isEmpty ? 'Nothing' : targets.join(', '),
            onPressed: (context) =>
                _open(context, '$title to', _Shows.destinations),
          ),
        if (mode || others.isNotEmpty || switches.length > _mostKeys)
          ConsoleLinkRow(
            label: telling == null ? 'Settings' : _label(telling),
            value: telling == null ? '' : _now(telling),
            onPressed: (context) => _open(context, title, _Shows.settings),
          ),
      ],
      children: [
        if (level != null) _setting(context, level),
        if (transport != null) _transport(context, transport),
        if (switches.isNotEmpty)
          _keys(context, switches.take(_mostKeys).toList()),
      ],
    );
  }

  Future<void> _set(
    BuildContext context,
    DestinationControlVm control,
    double value,
  ) async {
    final error = await store.set(control, value);
    if (error != null && context.mounted) {
      showConsoleNotice(
        context,
        ConsoleNotice(error, icon: Icons.sync_problem, problem: true),
      );
    }
  }

  bool _usable(DestinationControlVm control) =>
      !control.readOnly && store.value(control) != null && store.ready(control);

  String _reason(DestinationControlVm control) =>
      store.value(control) == null ? 'Not read yet.' : 'Not available now.';

  Widget _mode() => ConsoleChoicesRow<TalkbackModePreference>(
    label: 'Talk key',
    options: const [
      (TalkbackModePreference.momentary, 'Hold'),
      (TalkbackModePreference.latch, 'Tap'),
      (TalkbackModePreference.auto, 'Both'),
    ],
    selected: store.talkbackMode,
    onSelected: (mode) => unawaited(store.setTalkbackMode(mode)),
  );

  /// What is on or off, all of it seen at once.
  Widget _keys(
    BuildContext context,
    List<DestinationControlVm> controls, {
    bool small = false,
  }) {
    final names = {for (final control in controls) _label(control)};
    final fit = ConsoleSharedFit(names);
    final scale = MediaQuery.textScalerOf(context).scale(100) / 100;
    final longest = names.fold(
      0.0,
      (most, name) => math.max(
        most,
        consoleTextWidth(
          context,
          name,
          AppDesign.type(AppDesign.controlLabel, weight: FontWeight.w600),
        ),
      ),
    );
    return ConsoleKeys(
      fill: true,
      leastWidth: small
          ? AppDesign.touchTarget * 1.5
          : math.max(
              AppDesign.touchTarget * 2,
              (longest + 2 * AppDesign.spaceSm) / scale,
            ),
      most: small ? 6 : _mostKeys,
      children: [
        for (final control in controls) _switchKey(context, control, fit),
      ],
    );
  }

  Widget _switchKey(
    BuildContext context,
    DestinationControlVm control,
    ConsoleSharedFit fit,
  ) {
    final on = store.value(control) == 1;
    final label = _label(control);
    return ConsoleKey(
      expand: true,
      toggle: true,
      horizontalPadding: AppDesign.spaceXs,
      label: label,
      fit: fit,
      semanticLabel: '$title, $label',
      tone: control.isMute || control.id == 'mute'
          ? ConsoleKeyTone.mute
          : ConsoleKeyTone.accent,
      on: on,
      unavailableReason: _reason(control),
      onPressed: _usable(control)
          ? () => _set(context, control, on ? 0 : 1)
          : null,
    );
  }

  /// What a player can do, with a line around what it does now.
  Widget _transport(BuildContext context, DestinationControlVm control) {
    final now = store.value(control);
    return ConsoleKeys(
      fill: true,
      leastWidth: AppDesign.touchTarget * 2,
      children: [
        for (final choice in control.choices)
          ConsoleKey(
            expand: true,
            toggle: true,
            horizontalPadding: AppDesign.spaceXs,
            label: choice.label,
            semanticLabel: '$title, ${choice.label}',
            outlined: true,
            on: choice.value == now,
            unavailableReason: _reason(control),
            onPressed: _usable(control)
                ? () => _set(context, control, choice.value)
                : null,
          ),
      ],
    );
  }

  Widget _setting(BuildContext context, DestinationControlVm control) {
    if (control.readOnly) {
      return ConsoleReadoutRow(
        label: _label(control),
        value: control.numeric
            ? _text(control, store.value(control))
            : control.valueLabel ?? '–',
      );
    }
    if (control.numeric) {
      return ListenableBuilder(
        listenable: store.levels,
        builder: (context, _) => _range(context, control),
      );
    }
    final value = store.value(control);
    final usable = _usable(control);
    final label = _label(control);
    if (control.choices.length <= _mostKeys) {
      return ConsoleChoicesRow<double>(
        label: label,
        semanticLabel: '$title, $label',
        options: [
          for (final choice in control.choices) (choice.value, choice.label),
        ],
        selected: value,
        unavailableReason: _reason(control),
        onSelected: usable ? (next) => _set(context, control, next) : null,
      );
    }
    return Builder(
      builder: (anchor) => ConsoleChoiceRow(
        label: label,
        semanticLabel: '$title, $label',
        value:
            control.choices
                .where((choice) => choice.value == value)
                .firstOrNull
                ?.label ??
            '–',
        onTap: usable
            ? () async {
                final next = await showAnchoredMenu<double>(anchor, [
                  for (final choice in control.choices)
                    CheckedPopupMenuItem(
                      value: choice.value,
                      checked: choice.value == value,
                      height: AppDesign.controlHeight,
                      child: Text(choice.label),
                    ),
                ]);
                if (next != null && context.mounted && _usable(control)) {
                  await _set(context, control, next);
                }
              }
            : null,
      ),
    );
  }

  String _text(DestinationControlVm control, double? value) {
    final wire = value == null ? null : control.wireValue(value);
    if (wire == null) return '–';
    if (control.positions.isNotEmpty) {
      return control.positions
              .where((position) => position.value == wire)
              .firstOrNull
              ?.label ??
          '–';
    }
    if (control.unit == 'dB' && wire <= control.min! && wire <= -90) {
      return '−∞ dB';
    }
    if (control.unit == 'Hz' && wire >= 1000) {
      return '${(wire / 1000).toStringAsFixed(wire < 10000 ? 2 : 1)} kHz';
    }
    return '${wire.toStringAsFixed(control.decimals)} ${control.unit}'.trim();
  }

  /// Moves only from where it is, and has no way to jump.
  Widget _range(BuildContext context, DestinationControlVm control) {
    final law = part!.law(control)!;
    final value = store.value(control);
    final text = _text(control, value);
    return ConsoleSlider(
      headed: true,
      label: _label(control),
      semanticLabel: '$title, ${_label(control)}',
      value: value == null ? 0 : law.positionOf(value).clamp(0, 1).toDouble(),
      min: 0,
      max: 1,
      text: text,
      format: (position) => _text(control, law.valueAt(position)),
      fillFromStart: true,
      resetEnabled: false,
      enabled: _usable(control),
      onChanged: (position) => _set(context, control, law.valueAt(position)),
    );
  }
}

/// The talk keys at the bottom of the page, where a thumb finds them.
class _TalkKeys extends StatelessWidget {
  final MonitorStore store;
  final List<(MonitorPart, Talkback)> parts;
  const _TalkKeys({required this.store, required this.parts});

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(vertical: AppDesign.spaceMd),
    child: ConsoleKeys(
      fill: true,
      columns: math.min(2, parts.length),
      children: [
        for (final (part, talk) in parts)
          _TalkKey(
            key: ValueKey((part.enable!.target, part.enable!.surface)),
            talkback: talk,
            mode: part.latch
                ? store.talkbackMode
                : TalkbackModePreference.momentary,
            name: part.name,
          ),
      ],
    ),
  );
}

/// One talk key. A keyboard can hold it as well.
class _TalkKey extends StatefulWidget {
  final Talkback talkback;
  final TalkbackModePreference mode;
  final String name;
  const _TalkKey({
    super.key,
    required this.talkback,
    required this.mode,
    required this.name,
  });

  @override
  State<_TalkKey> createState() => _TalkKeyState();
}

class _TalkKeyState extends State<_TalkKey> {
  LogicalKeyboardKey? _held;

  KeyEventResult _key(FocusNode _, KeyEvent event) {
    final gesture = widget.talkback.gesture;
    final key = event.logicalKey;
    if (key != LogicalKeyboardKey.space && key != LogicalKeyboardKey.enter) {
      return KeyEventResult.ignored;
    }
    if (event is KeyDownEvent && _held == null && gesture.takesPress) {
      _held = key;
      gesture.press(widget.mode);
    } else if (event is KeyUpEvent && key == _held) {
      _held = null;
      gesture.release();
    }
    return KeyEventResult.handled;
  }

  void _cancel() {
    if (_held == null) return;
    _held = null;
    widget.talkback.gesture.cancel();
  }

  @override
  void dispose() {
    _cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Focus(
    onKeyEvent: _key,
    onFocusChange: (focused) {
      if (!focused) _cancel();
      if (mounted) setState(() {});
    },
    child: Builder(
      builder: (context) {
        final focused = Focus.of(context).hasFocus;
        return DecoratedBox(
          position: DecorationPosition.foreground,
          decoration: BoxDecoration(
            borderRadius: AppDesign.actionCorners,
            border: focused
                ? Border.all(color: ConsolePalette.of(context).accent)
                : null,
          ),
          child: ExcludeFocus(
            child: TalkbackKey(
              talkback: widget.talkback,
              mode: widget.mode,
              name: widget.name,
              builder: (context, on) {
                final gesture = widget.talkback.gesture;
                final usable = on || gesture.canPress || gesture.held;
                final act = on
                    ? 'Talking'
                    : switch (widget.mode) {
                        TalkbackModePreference.momentary => 'Hold to talk',
                        TalkbackModePreference.latch => 'Tap to talk',
                        TalkbackModePreference.auto => 'Tap or hold to talk',
                      };
                Widget line(String text, double size, FontWeight weight) =>
                    ConsoleFitText(
                      [text],
                      leastSize: AppDesign.microText,
                      style: AppDesign.text(
                        size: size,
                        weight: weight,
                        height: AppDesign.lineHeight,
                      ),
                    );
                return ConsoleKey(
                  height: AppDesign.touchTarget + AppDesign.spaceLg,
                  expand: true,
                  label: act,
                  glyph: Row(
                    spacing: AppDesign.spaceSm,
                    children: [
                      Icon(
                        on ? Icons.mic : Icons.mic_none,
                        size: AppDesign.iconSize,
                      ),
                      Expanded(
                        child: Column(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            line(
                              widget.name,
                              AppDesign.minorText,
                              FontWeight.w500,
                            ),
                            line(act, AppDesign.controlLabel, FontWeight.w600),
                          ],
                        ),
                      ),
                    ],
                  ),
                  on: on,
                  tone: ConsoleKeyTone.accent,
                  onPressed: usable || gesture.busy ? () {} : null,
                );
              },
            ),
          ),
        );
      },
    ),
  );
}

/// In the bar of every page while an oscillator is heard.
class OscillatorStopKey extends StatelessWidget {
  final MonitorStore store;
  final EdgeInsetsGeometry margin;
  const OscillatorStopKey(
    this.store, {
    super.key,
    this.margin = EdgeInsets.zero,
  });

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: store,
    builder: (context, _) {
      if (!store.oscillatorRuns) return const SizedBox.shrink();
      return Padding(padding: margin, child: ConsoleIconButton(
        label: 'Stop oscillator',
        filled: true,
        onPressed: () async {
          final error = await store.stopOscillator();
          if (error != null && context.mounted) {
            showConsoleNotice(
              context,
              ConsoleNotice(error, icon: Icons.sync_problem, problem: true),
            );
          }
        },
        child: Icon(
          Icons.graphic_eq,
          size: AppDesign.iconSize,
          color: ConsolePalette.of(context).amber,
        ),
      ));
    },
  );
}
