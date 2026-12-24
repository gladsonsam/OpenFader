import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/steps.dart';
import '../../state/app_store.dart';
import '../../ui/console.dart';
import '../../u4law.dart';
import '../controller.dart';
import '../design.dart' show mixerBox;
import 'fader.dart' show PanelSection;

/// A row of a strip that shows readings of its channel. A tap opens the page
/// where they are changed.
class StripReading extends StatelessWidget {
  final String label;
  final VoidCallback? onTap;
  final Widget child;
  const StripReading({
    super.key,
    required this.label,
    this.onTap,
    required this.child,
  });

  @override
  Widget build(BuildContext context) => Semantics(
    button: onTap != null,
    excludeSemantics: true,
    label: label,
    onTap: onTap,
    child: _Well(
      child: Material(
        type: MaterialType.transparency,
        child: InkWell(
          onTap: onTap,
          child: Padding(
            padding: const EdgeInsets.symmetric(
              horizontal: AppDesign.spaceXs,
            ),
            child: child,
          ),
        ),
      ),
    ),
  );
}

/// The frame of the processing rack, so these rows belong to it.
class _Well extends StatelessWidget {
  final Widget child;
  const _Well({required this.child});

  @override
  Widget build(BuildContext context) {
    return Container(
      clipBehavior: Clip.antiAlias,
      decoration: rowSurface(context),
      foregroundDecoration: rowOutline(context),
      child: child,
    );
  }
}

/// The surface of a row, which the panel of the strip gives where it has one.
BoxDecoration rowSurface(BuildContext context) => PanelSection.of(context)
    ? BoxDecoration(color: ConsolePalette.of(context).rowSurface)
    : BoxDecoration(
        color: ConsolePalette.of(context).well,
        borderRadius: AppDesign.radius,
      );

BoxDecoration? rowOutline(BuildContext context) => PanelSection.of(context)
    ? null
    : BoxDecoration(
        borderRadius: AppDesign.radius,
        border: Border.all(color: ConsolePalette.of(context).line),
      );

Widget _line(
  BuildContext context,
  String text, {
  List<String> short = const [],
  Color? color,
  bool bold = false,
}) => ConsoleFitText(
  [text, ...short],
  leastSize: AppDesign.microText,
  textAlign: TextAlign.start,
  style: AppDesign.type(
    AppDesign.caption,
    color: color ?? ConsolePalette.of(context).text,
    weight: bold ? FontWeight.w600 : FontWeight.w400,
  ),
);

class StripSourceCell extends StatelessWidget {
  final MixerChannel channel;
  final AppStore store;
  final VoidCallback? onTap;
  const StripSourceCell({
    super.key,
    required this.channel,
    required this.store,
    this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final source = store.stripSource(channel.channel!);
    return StripReading(
      label: '${channel.name} source, ${source ?? 'not reported'}',
      onTap: onTap,
      child: Center(
        child: Text(
          source ?? '–',
          maxLines: 2,
          textAlign: TextAlign.center,
          overflow: TextOverflow.ellipsis,
          style: AppDesign.type(
            AppDesign.caption,
            color: ConsolePalette.of(context).text,
            weight: FontWeight.w600,
          ),
        ),
      ),
    );
  }
}

/// DCAs and mute groups as numbered marks: D for a DCA, M for a mute group.
class StripGroupsCell extends StatelessWidget {
  final MixerChannel channel;
  final AppStore store;
  final VoidCallback? onTap;
  const StripGroupsCell({
    super.key,
    required this.channel,
    required this.store,
    this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final groups = store.stripGroups(channel.channel!);
    final names = groups == null
        ? 'not reported'
        : groups.isEmpty
        ? 'none'
        : groups.map((group) => group.name).join(', ');
    Widget mark(String text, Color fill, Color ink) => Container(
      width: AppDesign.spaceXl,
      height: AppDesign.spaceLg,
      alignment: Alignment.center,
      decoration: BoxDecoration(
        color: fill,
        borderRadius: const BorderRadius.all(
          Radius.circular(AppDesign.spaceXs),
        ),
      ),
      child: _line(context, text, color: ink, bold: true),
    );
    return StripReading(
      label: '${channel.name} groups, $names',
      onTap: onTap,
      child: LayoutBuilder(
        builder: (context, box) {
          if (groups == null || groups.isEmpty) {
            return _Named('Groups', groups == null ? '–' : 'None');
          }
          const gap = AppDesign.spaceXs / 2;
          int fit(double room, double size) =>
              math.max(1, ((room + gap) / (size + gap)).floor());
          final places =
              fit(box.maxWidth, AppDesign.spaceXl) *
              fit(box.maxHeight, AppDesign.spaceLg);
          final shown = groups.length > places ? places - 1 : groups.length;
          return Center(
            child: Wrap(
              spacing: gap,
              runSpacing: gap,
              alignment: WrapAlignment.center,
              children: [
                for (final group in groups.take(shown))
                  group.mutes
                      ? mark('M${group.number}', p.mute, p.onDanger)
                      : mark('D${group.number}', p.bus, p.inkOn(p.bus)),
                if (shown < groups.length)
                  mark('+${groups.length - shown}', p.control, p.text),
              ],
            ),
          );
        },
      ),
    );
  }
}

/// Group and weight, over the gain the automix gives now.
class StripAutomixCell extends StatelessWidget {
  final MixerChannel channel;
  final AppStore store;
  final VoidCallback? onTap;
  const StripAutomixCell({
    super.key,
    required this.channel,
    required this.store,
    this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final ch = channel.channel!;
    final automix = store.stripAutomix(ch);
    final reading = automix == null
        ? 'not reported'
        : [automix.group, if (automix.on) ?automix.weight].join(', ');
    return StripReading(
      label: '${channel.name} automix, $reading',
      onTap: onTap,
      child: automix == null || !automix.on
          ? _Named('Automix', automix?.group ?? '–', short: 'Auto')
          : Column(
              mainAxisAlignment: MainAxisAlignment.center,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Row(
                  children: [
                    Expanded(child: _line(context, automix.group, bold: true)),
                    if (automix.weight case final weight?)
                      _line(context, weight, color: p.textSecondary),
                  ],
                ),
                const SizedBox(height: AppDesign.spaceXs),
                // It moves all the time. Alone, it leaves the strip as it is.
                RepaintBoundary(
                  child: SizedBox(
                    height: AppDesign.spaceSm,
                    child: CustomPaint(
                      painter: _GainPainter(p, store.stripAutomixGain(ch)),
                    ),
                  ),
                ),
              ],
            ),
    );
  }
}

/// Says what a row is while it has little to show.
class _Named extends StatelessWidget {
  final String name, value;
  final String? short;
  const _Named(this.name, this.value, {this.short});

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return Center(
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          _line(context, name, short: [?short], color: p.mutedText),
          _line(context, value, color: p.textSecondary, bold: true),
        ],
      ),
    );
  }
}

/// Levels to the chosen mixes. Dragging sideways changes one.
class StripSendsCell extends StatelessWidget {
  final MixerChannel channel;
  final AppStore store;

  /// Each has a place here, so they are in line with those of other strips.
  final List<StripSend> sends;

  /// The ones this strip shows, by key.
  final Set<String> shown;
  final VoidCallback? onTap;
  final VoidCallback? onTouch;
  const StripSendsCell({
    super.key,
    required this.channel,
    required this.store,
    required this.sends,
    required this.shown,
    this.onTap,
    this.onTouch,
  });

  @override
  Widget build(BuildContext context) => _Well(
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        for (final send in sends)
          Expanded(
            child:
                shown.contains(send.key) &&
                    store.stripHasSend(channel.channel!, send.key)
                ? _Send(
                    key: ValueKey((
                      store.engine.session,
                      channel.key,
                      send.key,
                    )),
                    channel: channel,
                    store: store,
                    send: send,
                    onTap: onTap,
                    onTouch: onTouch,
                  )
                : const SizedBox.shrink(),
          ),
      ],
    ),
  );
}

final _lastNumber = RegExp(r'\d+$');

class _Send extends StatefulWidget {
  final MixerChannel channel;
  final AppStore store;
  final StripSend send;
  final VoidCallback? onTap;
  final VoidCallback? onTouch;
  const _Send({
    super.key,
    required this.channel,
    required this.store,
    required this.send,
    this.onTap,
    this.onTouch,
  });

  @override
  State<_Send> createState() => _SendState();
}

class _SendState extends State<_Send> {
  bool Function(double)? _drag;
  double _at = 0, _start = 0;

  AppStore get _store => widget.store;
  int get _ch => widget.channel.channel!;

  void _begin(double level) {
    widget.onTouch?.call();
    _drag = _store.beginStripSend(_ch, widget.send.key);
    _at = _start = dbToPos(level);
  }

  void _move(double by) {
    _at = (_at + by).clamp(0.0, 1.0);
    if (_drag?.call(_at) == false) _drag = null;
  }

  void _nudge(double level, double by) {
    _begin(level);
    _move(stepped(_at, by) - _at);
    _drag = null;
  }

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return LayoutBuilder(
      builder: (context, box) => ValueListenableBuilder<double?>(
        valueListenable: _store.stripSendNote(_ch, widget.send.slot),
        builder: (context, level, _) {
          final editable =
              level != null && _store.canEditStripSend(_ch, widget.send.key);
          // Whole decibels leave room for the name of the mix.
          String read(double level) =>
              level.isFinite && level <= -10 && level > -90
              ? '${level.round()}'
              : fmtDb(dbToPos(level));
          final reading = level == null ? '–' : read(level);
          String after(double by) =>
              '${read(posToDb(stepped(dbToPos(level!), by)))} dB';
          return Semantics(
            slider: true,
            enabled: editable,
            excludeSemantics: true,
            label: '${widget.channel.name} send to ${widget.send.name}',
            value: level == null ? 'not reported' : '$reading dB',
            onTap: widget.onTap,
            increasedValue: editable ? after(.02) : null,
            decreasedValue: editable ? after(-.02) : null,
            onIncrease: editable ? () => _nudge(level, .02) : null,
            onDecrease: editable ? () => _nudge(level, -.02) : null,
            child: ConsoleFocus(onTap: widget.onTap, onStep: editable ? (up) => _nudge(level, up ? .02 : -.02) : null, child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onTap: widget.onTap,
              child: ConsoleDragArea(
                onStart: editable ? (_) => _begin(level) : null,
                onUpdate: editable
                    ? (drag) => _move(drag.delta.dx / box.maxWidth)
                    : null,
                onEnd: (_) => _drag = null,
                onCancel: () {
                  _drag?.call(_start);
                  _drag = null;
                },
                child: Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: AppDesign.spaceXs,
                  ),
                  child: Column(
                    mainAxisAlignment: MainAxisAlignment.center,
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      Row(
                        children: [
                          Expanded(
                            child: _line(
                              context,
                              widget.send.name,
                              short: [
                                widget.send.short,
                                // The number alone, on the narrowest strip.
                                ?_lastNumber.stringMatch(widget.send.short),
                              ],
                              color: p.textSecondary,
                            ),
                          ),
                          _line(context, reading, bold: true),
                        ],
                      ),
                      const SizedBox(height: AppDesign.spaceXs),
                      SizedBox(
                        height: AppDesign.spaceSm,
                        child: CustomPaint(
                          painter: _BarPainter(
                            p,
                            level == null ? null : dbToPos(level),
                            editable ? p.display.bus : p.display.mutedText,
                            knob: editable,
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),),
          );
        },
      ),
    );
  }
}

/// The gain of the automix as a bar that paints itself again when it moves.
class _GainPainter extends CustomPainter {
  final ConsolePalette p;
  final ValueListenable<double?> gain;
  _GainPainter(this.p, this.gain) : super(repaint: gain);

  @override
  void paint(Canvas canvas, Size size) {
    final now = gain.value;
    _BarPainter(
      p,
      now == null ? null : 1 - (now.abs() / 30).clamp(0, 1),
      p.meter,
    ).paint(canvas, size);
  }

  @override
  bool shouldRepaint(_GainPainter old) => old.p != p || old.gain != gain;
}

class _BarPainter extends CustomPainter {
  final ConsolePalette p;
  final double? amount;
  final Color color;
  final bool knob;
  const _BarPainter(this.p, this.amount, this.color, {this.knob = false});

  @override
  void paint(Canvas canvas, Size size) {
    final track = Rect.fromLTWH(0, size.height / 2 - 3, size.width, 6);
    mixerBox(
      canvas,
      track,
      p.groove(p.control),
      radius: 3,
      border: p.lineCtl,
    );
    final amount = this.amount;
    if (amount == null) return;
    final x = (size.width - 3) * amount.clamp(0.0, 1.0);
    if (x > 0) {
      mixerBox(canvas, Rect.fromLTWH(0, track.top + 1, x, 4), color, radius: 2);
    }
    if (knob) {
      mixerBox(canvas, Rect.fromLTWH(x, 0, 3, size.height), p.panKnob, radius: 1);
    }
  }

  @override
  bool shouldRepaint(_BarPainter old) =>
      old.amount != amount ||
      old.color != color ||
      old.knob != knob ||
      old.p != p;
}
