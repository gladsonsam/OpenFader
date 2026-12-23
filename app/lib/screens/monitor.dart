// Monitor, talkback and oscillator, as far as the mixer has them.
import 'dart:async';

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

  /// What was asked for, until the mixer reports it. Null when not read yet.
  double? value(DestinationControlVm control);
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

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: widget.store,
    builder: (context, _) {
      final store = widget.store;
      final talkback = store.talkback;
      final latch = talkback.any((part) => part.latch);
      // What all talkbacks share comes first.
      final shared = talkback.where((part) => part.enable == null).toList();
      final groups = [
        [
          for (final part in store.monitor)
            _Part(store: store, part: part, title: part.name),
        ],
        [
          if (latch || shared.isNotEmpty)
            _Part(
              store: store,
              part: shared.firstOrNull,
              title: shared.firstOrNull?.name ?? 'Talkback',
              mode: latch,
            ),
          for (final part in shared.skip(1))
            _Part(store: store, part: part, title: part.name),
          for (final part in talkback)
            if (part.enable != null)
              _Part(store: store, part: part, title: part.name),
        ],
        [
          for (final part in store.oscillator)
            _Part(store: store, part: part, title: part.name, oscillator: true),
        ],
      ].where((group) => group.isNotEmpty).toList();
      if (groups.isEmpty) {
        return const ConsoleStatus(
          label: 'No monitor on this mixer',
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
            return SingleChildScrollView(
              padding: const EdgeInsets.all(AppDesign.spaceMd),
              child: Center(
                child: ConstrainedBox(
                  constraints: BoxConstraints(
                    maxWidth: columns.length * _columnWidth,
                  ),
                  child: Row(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    spacing: AppDesign.spaceMd,
                    children: [
                      for (final column in columns)
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            children: [
                              for (final (index, part) in column.indexed) ...[
                                ConsoleSectionTitle(
                                  part.title,
                                  first: index == 0,
                                ),
                                part,
                              ],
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

/// The settings of one part, in rows made from what the mixer says of them.
class _Part extends StatelessWidget {
  final MonitorStore store;
  final MonitorPart? part;
  final String title;

  /// With the choice of how the talk keys work.
  final bool mode;
  final bool oscillator;
  const _Part({
    required this.store,
    required this.part,
    required this.title,
    this.mode = false,
    this.oscillator = false,
  });

  static const _mostKeys = 4;
  static const _talkHeight = 72.0;

  static bool _switch(DestinationControlVm control) =>
      control.isSwitch ||
      control.choices.length == 2 &&
          control.choices.first.value == 0 &&
          control.choices.first.label == 'Off' &&
          control.choices.last.value == 1 &&
          control.choices.last.label == 'On';

  /// Without the name of the part, which stands over it.
  String _label(DestinationControlVm control) {
    if (const {'enable', 'power'}.contains(control.id)) return 'On';
    final label = control.label;
    if (!label.toLowerCase().startsWith('${title.toLowerCase()} ')) {
      return label;
    }
    final rest = label.substring(title.length + 1);
    return rest[0].toUpperCase() + rest.substring(1);
  }

  @override
  Widget build(BuildContext context) {
    final part = this.part;
    final talk = part == null ? null : store.talk(part);
    final controls = part?.controls ?? const <DestinationControlVm>[];
    final destinations = [...?part?.destinations];
    final rest = [
      for (final control in controls)
        if (!destinations.contains(control) &&
            (talk == null || control.id != 'enable'))
          control,
    ];
    final switches = [
      for (final control in rest)
        if (_switch(control) && !control.readOnly) control,
    ];
    final level = rest.where((control) => control.id == 'level').firstOrNull;
    return ConsoleSections(
      children: [
        if (part != null && talk != null) _talk(context, part, talk),
        if (mode) _mode(context),
        // What sounds by itself has its switch over the level.
        if (level != null && !oscillator) _range(context, level),
        if (switches.isNotEmpty) _switches(context, switches),
        if (level != null && oscillator) _range(context, level),
        for (final control in rest)
          if (control != level && !switches.contains(control))
            _setting(context, control),
        if (destinations.isNotEmpty) ...[
          const Padding(
            padding: EdgeInsets.fromLTRB(
              AppDesign.spaceMd,
              AppDesign.spaceMd,
              AppDesign.spaceMd,
              AppDesign.spaceSm,
            ),
            child: ConsoleText('Send to'),
          ),
          _destinations(context, destinations),
        ],
        if (oscillator && part?.enable == null)
          const ConsolePanelNote('Keeps running after the app closes.'),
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

  Widget _talk(BuildContext context, MonitorPart part, Talkback talk) =>
      _TalkKey(
        talkback: talk,
        mode: part.latch
            ? store.talkbackMode
            : TalkbackModePreference.momentary,
        name: title,
        height: _talkHeight,
      );

  Widget _mode(BuildContext context) => _labelled('Talk key', [
    for (final mode in TalkbackModePreference.values)
      ConsoleKey(
        section: true,
        toggle: true,
        horizontalPadding: AppDesign.spaceXs,
        label: switch (mode) {
          TalkbackModePreference.momentary => 'Hold',
          TalkbackModePreference.latch => 'Tap',
          TalkbackModePreference.auto => 'Both',
        },
        semanticLabel: switch (mode) {
          TalkbackModePreference.momentary => 'Hold to talk',
          TalkbackModePreference.latch => 'Tap to talk',
          TalkbackModePreference.auto => 'Tap or hold to talk',
        },
        tone: ConsoleKeyTone.accent,
        on: mode == store.talkbackMode,
        onPressed: () => unawaited(store.setTalkbackMode(mode)),
      ),
  ]);

  static Widget _labelled(String label, List<Widget> keys) => ConsoleSectionRow(
    children: [
      Container(
        width: AppDesign.inlineLabelWidth + AppDesign.spaceMd,
        padding: const EdgeInsets.only(left: AppDesign.spaceMd),
        alignment: Alignment.centerLeft,
        child: ConsoleText(label, maxLines: 1, overflow: TextOverflow.ellipsis),
      ),
      for (final key in keys) Expanded(child: key),
    ],
  );

  Widget _switchKey(
    BuildContext context,
    DestinationControlVm control, {
    double horizontalPadding = AppDesign.spaceSm,
  }) {
    final on = store.value(control) == 1;
    final label = _label(control);
    return ConsoleKey(
      section: true,
      toggle: true,
      horizontalPadding: horizontalPadding,
      label: label,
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

  Widget _switches(BuildContext context, List<DestinationControlVm> switches) =>
      ConsoleSectionGrid(
        columns: _mostKeys,
        height: ConsoleSectionRow.heightOf(context),
        children: [
          for (final control in switches) _switchKey(context, control),
        ],
      );

  Widget _destinations(
    BuildContext context,
    List<DestinationControlVm> destinations,
  ) => LayoutBuilder(
    builder: (context, box) => ConsoleSectionGrid(
      columns:
          (box.maxWidth /
                  MediaQuery.textScalerOf(context)
                      .scale(AppDesign.touchTarget * 1.75))
              .floor()
              .clamp(1, 6),
      height: ConsoleSectionRow.heightOf(context),
      children: [
        for (final control in destinations)
          _switchKey(context, control, horizontalPadding: AppDesign.spaceXs),
      ],
    ),
  );

  Widget _setting(BuildContext context, DestinationControlVm control) {
    if (control.readOnly) {
      return ConsolePreferenceRow(
        label: _label(control),
        trailing: ConsoleText(control.valueLabel ?? '–'),
      );
    }
    if (control.numeric) return _range(context, control);
    final value = store.value(control);
    final usable = _usable(control);
    final label = _label(control);
    if (control.choices.length <= _mostKeys) {
      return _labelled(label, [
        for (final choice in control.choices)
          ConsoleKey(
            section: true,
            toggle: true,
            horizontalPadding: AppDesign.spaceXs,
            label: choice.label,
            semanticLabel: '$title, $label, ${choice.label}',
            tone: ConsoleKeyTone.accent,
            on: choice.value == value,
            unavailableReason: _reason(control),
            onPressed: usable
                ? () => _set(context, control, choice.value)
                : null,
          ),
      ]);
    }
    return ConsoleSelectRow<double?>(
      label: label,
      labelWidth: AppDesign.inlineLabelWidth + AppDesign.spaceMd,
      value: value,
      options: [
        if (value == null) (null, '–'),
        for (final choice in control.choices) (choice.value, choice.label),
      ],
      onChanged: usable
          ? (next) {
              if (next != null) _set(context, control, next);
            }
          : null,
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
    return Container(
      constraints: BoxConstraints(
        minHeight: ConsoleSectionRow.heightOf(context),
      ),
      padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
      alignment: Alignment.center,
      child: ConsoleSlider(
        label: _label(control),
        value: value == null ? 0 : law.positionOf(value).clamp(0, 1).toDouble(),
        min: 0,
        max: 1,
        text: text,
        inline: true,
        fillFromStart: true,
        resetEnabled: false,
        showValue: false,
        enabled: _usable(control),
        onChanged: (position) => _set(context, control, law.valueAt(position)),
        trailing: SizedBox(
          width: MediaQuery.textScalerOf(context)
              .scale(AppDesign.touchTarget + AppDesign.spaceLg),
          child: ConsoleText(
            text,
            role: ConsoleTextRole.caption,
            weight: FontWeight.w600,
            textAlign: TextAlign.right,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ),
      ),
    );
  }
}

/// The talk key over the whole width. A keyboard can hold it as well.
class _TalkKey extends StatefulWidget {
  final Talkback talkback;
  final TalkbackModePreference mode;
  final String name;
  final double height;
  const _TalkKey({
    required this.talkback,
    required this.mode,
    required this.name,
    required this.height,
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
    if (event is KeyDownEvent && _held == null && gesture.canPress) {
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
                return ConsoleKey(
                  section: true,
                  height: widget.height,
                  expand: true,
                  icon: on ? Icons.mic : Icons.mic_none,
                  label: on
                      ? 'Talking'
                      : switch (widget.mode) {
                          TalkbackModePreference.momentary => 'Hold to talk',
                          TalkbackModePreference.latch => 'Tap to talk',
                          TalkbackModePreference.auto => 'Tap or hold to talk',
                        },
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
  const OscillatorStopKey(this.store, {super.key});

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: store,
    builder: (context, _) {
      if (!store.oscillatorRuns) return const SizedBox.shrink();
      return ConsoleIconButton(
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
      );
    },
  );
}
