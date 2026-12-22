import 'dart:async';

import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';

import '../../ui/console.dart';
import '../controller.dart';
import '../custom_buttons.dart';
import '../store.dart';
import 'banks.dart';

/// What a button does now. It reads and changes the same things as the normal
/// controls, so their limits and questions count here too.
class _ButtonNow {
  final String name;

  /// The words on the button, where they are not the kind and [name].
  final String? label, place;

  /// Lights like a mute.
  final bool mutes;

  /// What the mixer reports. Null has no on and off, or is not known.
  final bool? on;

  /// Why it does nothing now.
  final String? reason;

  /// Has to be confirmed first.
  final MixerActionReview? review;

  /// Which mix the change is for.
  final String? mix;

  /// Returns what went wrong.
  final FutureOr<String?> Function()? act;
  const _ButtonNow(
    this.name, {
    this.label,
    this.place,
    this.mutes = false,
    this.on,
    this.reason,
    this.review,
    this.mix,
    this.act,
  });

  /// Whether it can act for as long as it is held.
  bool get holds => reason == null && review == null && on != null;

  static _ButtonNow of(MixerController controller, ButtonAction action) {
    final now = _read(controller, action);
    if (controller.connected) return now;
    return _ButtonNow(
      now.name,
      label: now.label,
      place: now.place,
      mutes: now.mutes,
      on: null,
      mix: now.mix,
      reason: 'Mixer disconnected',
    );
  }

  static _ButtonNow _read(MixerController controller, ButtonAction action) {
    final store = controller.store;
    _ButtonNow missing(String reason) =>
        _ButtonNow(action.name, reason: reason);
    switch (action.kind) {
      case ButtonKind.mute || ButtonKind.solo:
        final (ch, reason) = controller.buttonStrip(action.target);
        if (ch == null) return missing(reason!);
        final at = ch.master ? -1 : ch.channel ?? -1;
        final ready = store.controlReadyNote(at).value;
        if (action.kind == ButtonKind.solo) {
          if (ch.master && !store.showMasterSolo) {
            return _ButtonNow(ch.name, reason: 'This mix has no solo');
          }
          return _ButtonNow(
            ch.name,
            on: controller.soloNoteOf(at).value,
            reason: ready & 8 != 0 ? null : store.soloUnavailableReason(at),
            review: store.soloReview(at),
            act: () {
              controller.toggleSolo(ch);
              return null;
            },
          );
        }
        final can = ready & 2 != 0;
        final locked = controller.muteLocked(ch);
        final destination = store.mixerFaderDestination;
        return _ButtonNow(
          ch.name,
          on: can
              ? controller.muteNoteOf(ch.channel, ch.master).value
              : !ch.master && !store.surfaceMuteOffered(at)
              ? store.channelMuteOf(at).value
              : null,
          mix: ch.master ? null : controller.sendsOnFadersBusName,
          reason: can
              ? locked
                    ? 'Mute locked. Hold Mute on the strip to unlock.'
                    : null
              : ch.master || store.surfaceMuteOffered(at)
              ? 'Mute unavailable'
              : 'No send mute on this mixer',
          act: () {
            controller.toggleMute(
              ch,
              guard: () => store.mixerFaderDestination == destination,
            );
            return null;
          },
        );
      case ButtonKind.muteGroup:
        final index = int.tryParse(action.target) ?? -1;
        if (index < 0 || index >= controller.muteGroupCount) {
          return missing('Not on this mixer');
        }
        final group = store.muteGroup(index);
        return _ButtonNow(
          controller.muteGroupLabel(index),
          on: group.muted,
          reason: group.toggle == null && group.review == null
              ? group.reason ?? 'Group unavailable'
              : group.reason,
          review: group.review,
          act: () {
            group.toggle?.call();
            return null;
          },
        );
      case ButtonKind.page:
        final page = controller.pages
            .where((page) => page.key == action.target)
            .firstOrNull;
        if (page == null) return missing('This page is gone');
        return _ButtonNow(
          page.page.name,
          on: page.key == controller.selectionKey,
          act: () {
            unawaited(controller.openPage(page.key));
            return null;
          },
        );
      case ButtonKind.mix:
        final row = store.busRows
            .where((row) => row.id == action.target)
            .firstOrNull;
        if (row == null) return missing('Not on this mixer');
        return _ButtonNow(
          row.name,
          on: row.active,
          act: () {
            store.selectBus(row.id);
            return null;
          },
        );
      case ButtonKind.effect ||
          ButtonKind.tap ||
          ButtonKind.scene ||
          ButtonKind.snapshot:
        final target = controller.buttonTargets?.targets
            .where((t) => t.kind == action.kind && t.key == action.target)
            .firstOrNull;
        if (target == null) {
          return missing(
            action.kind == ButtonKind.scene ||
                    action.kind == ButtonKind.snapshot
                ? 'No longer in the library'
                : 'Not on this mixer now',
          );
        }
        return _ButtonNow(
          target.name,
          label: target.label,
          place: target.place,
          mutes: target.mutes,
          on: target.on,
          reason: target.reason,
          review: target.review,
          act: target.act,
        );
    }
  }

  static Listenable changes(MixerController controller, ButtonAction action) {
    final ch = switch (action.kind) {
      ButtonKind.mute ||
      ButtonKind.solo => controller.buttonStrip(action.target).$1,
      _ => null,
    };
    final at = ch == null || ch.master ? -1 : ch.channel ?? -1;
    return Listenable.merge([
      controller,
      ?controller.buttonTargets?.changes,
      if (ch != null) ...[
        controller.store.controlReadyNote(at),
        action.kind == ButtonKind.mute
            ? Listenable.merge([
                controller.muteNoteOf(ch.channel, ch.master),
                if (at >= 0) controller.store.channelMuteOf(at),
              ])
            : controller.soloNoteOf(at),
      ],
    ]);
  }
}

/// A change that lasts as long as a button is held. It outlives the button, so
/// a page that closes under the finger does not leave the change behind.
class _Held {
  final MixerController controller;
  final ButtonAction action;
  final bool to;

  /// A mute belongs to the mix it was made in, so it ends with that mix.
  final bool _ofMix;
  final Listenable _changes;
  Timer? _patience;
  bool _done = false;

  _Held(this.controller, this.action, this.to)
    : _ofMix = action.kind == ButtonKind.mute,
      _changes = _ButtonNow.changes(controller, action) {
    if (_ofMix) controller.store.beforeMixChange.add(_leaveMix);
  }

  void release() {
    if (_done || _patience != null) return;
    _patience = Timer(const Duration(seconds: 3), _giveUp);
    _changes.addListener(_back);
    _back();
  }

  void _leaveMix() {
    release();
    if (!_done) _giveUp();
  }

  /// The mixer can report the first change after the finger is up.
  void _back() {
    if (_done) return;
    final now = _ButtonNow.of(controller, action);
    if (!now.holds || now.on != to) return;
    _finish();
    now.act?.call();
  }

  void _giveUp() {
    if (_done) return;
    _finish();
    if (_ButtonNow.of(controller, action).on == !to) return;
    final name = action.kind == ButtonKind.muteGroup
        ? 'Mute group ${action.name}'
        : action.kind == ButtonKind.effect
        ? action.name
        : '${action.name} ${action.kind.label.toLowerCase()}';
    controller.store.showControlNotice(
      'Check $name. It may still be ${to ? 'on' : 'off'}.',
    );
  }

  void _finish() {
    _done = true;
    _patience?.cancel();
    _changes.removeListener(_back);
    controller.store.beforeMixChange.remove(_leaveMix);
  }
}

/// A button someone added. In an edit a tap goes to [onEdit].
class CustomButtonKey extends StatefulWidget {
  final MixerController controller;
  final CustomButton button;
  final ValueChanged<BuildContext>? onEdit;
  const CustomButtonKey({
    super.key,
    required this.controller,
    required this.button,
    this.onEdit,
  });

  @override
  State<CustomButtonKey> createState() => _CustomButtonKeyState();
}

class _CustomButtonKeyState extends State<CustomButtonKey> {
  _Held? _held;

  ButtonAction get _action => widget.button.action;
  _ButtonNow get _now => _ButtonNow.of(widget.controller, _action);

  void _say(String message) => showConsoleNotice(
    context,
    ConsoleNotice(message, icon: Icons.block, problem: true),
  );

  Future<void> _run() async {
    final now = _now;
    if (now.reason case final reason?) return _say(reason);
    if (now.review case final review?) {
      return reviewMixerAction(context, review);
    }
    final error = await now.act?.call();
    if (error != null && mounted) _say(error);
  }

  void _press() {
    final now = _now;
    if (!now.holds) return unawaited(_run());
    _held = _Held(widget.controller, _action, !now.on!);
    unawaited(_run());
  }

  void _release() {
    _held?.release();
    _held = null;
  }

  @override
  void didUpdateWidget(CustomButtonKey old) {
    super.didUpdateWidget(old);
    if (old.button != widget.button || widget.onEdit != null) _release();
  }

  @override
  void dispose() {
    _release();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: _ButtonNow.changes(widget.controller, _action),
    builder: (context, _) {
      final now = _now;
      final hold = widget.button.hold && _action.kind.switches;
      final kind = now.label ?? _action.kind.label;
      final verb = [
        [if (hold) 'Hold', kind, ?now.mix].join(' · '),
        if (now.mix case final mix?) '$kind · $mix',
        if (hold) 'Hold · $kind',
        kind,
      ];
      final p = ConsolePalette.of(context);
      final edit = widget.onEdit;
      final off = now.reason != null && edit == null;
      final spoken = [
        '${_action.kind.label} ${now.name}',
        ?now.mix,
        if (hold) 'while held',
        if (edit == null) ?now.reason,
      ].join(', ');
      Widget line(List<String> forms, double size, FontWeight weight) =>
          ConsoleFitText(
        forms,
        leastSize: AppDesign.microText,
        style: TextStyle(fontSize: size, fontWeight: weight, height: 1.15),
      );
      final key = ConsoleKey(
        label: now.name,
        semanticLabel: spoken,
        on: now.on ?? false,
        toggle: _action.kind.switches,
        tone: switch (_action.kind) {
          ButtonKind.mute || ButtonKind.muteGroup => ConsoleKeyTone.mute,
          ButtonKind.solo => ConsoleKeyTone.solo,
          _ when now.mutes => ConsoleKeyTone.mute,
          _ => ConsoleKeyTone.accent,
        },
        foreground: off ? p.mutedText : null,
        height: CustomButtonMetrics.face,
        expand: true,
        horizontalPadding: AppDesign.spaceXs,
        onPressed: edit != null ? () => edit(context) : _run,
        glyph: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            line(verb, AppDesign.minorText, FontWeight.w500),
            line([now.place ?? now.name], AppDesign.body, FontWeight.w600),
          ],
        ),
      );
      final faded = Opacity(opacity: off ? .6 : 1, child: key);
      if (!hold || edit != null) return faded;
      return Semantics(
        button: true,
        toggled: now.on ?? false,
        label: spoken,
        onTap: _run,
        excludeSemantics: true,
        child: RawGestureDetector(
          behavior: HitTestBehavior.opaque,
          excludeFromSemantics: true,
          gestures: {
            // Long enough to tell it from a scroll, and then it stays held
            // however the finger moves.
            LongPressGestureRecognizer:
                GestureRecognizerFactoryWithHandlers<
                  LongPressGestureRecognizer
                >(
                  () => LongPressGestureRecognizer(duration: _holdDelay),
                  (recognizer) => recognizer
                    ..onLongPress = _press
                    ..onLongPressUp = _release
                    ..onLongPressCancel = _release,
                ),
          },
          child: IgnorePointer(child: faded),
        ),
      );
    },
  );

  static const _holdDelay = Duration(milliseconds: 80);
}

abstract final class CustomButtonMetrics {
  static const face = AppDesign.touchTarget - AppDesign.spaceXs;

  /// The row of a page, below the toolbar.
  static const rowHeight = AppDesign.touchTarget + AppDesign.spaceSm;

  /// One button in that row, and the column that takes its place on a phone on
  /// its side.
  static const width = AppDesign.touchTarget * 2;
  static const columnWidth = AppDesign.touchTarget * 1.75;
}

typedef PlacedButton = ({ButtonPlace place, CustomButton button});

/// The buttons of the open page, in a row or in a column.
class CustomButtonStrip extends StatelessWidget {
  final MixerController controller;
  final List<PlacedButton> buttons;
  final Axis axis;
  const CustomButtonStrip({
    super.key,
    required this.controller,
    required this.buttons,
    this.axis = Axis.horizontal,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final across = axis == Axis.horizontal;
    final edit = controller.edit;
    return Container(
      height: across ? CustomButtonMetrics.rowHeight : null,
      width: across ? null : CustomButtonMetrics.columnWidth,
      decoration: BoxDecoration(
        color: p.processingPanel,
        border: Border(
          bottom: across ? BorderSide(color: p.line) : BorderSide.none,
        ),
      ),
      child: ListView.separated(
        key: PageStorageKey(('custom-buttons', axis)),
        primary: false,
        scrollDirection: axis,
        padding: const EdgeInsets.all(AppDesign.spaceXs),
        itemCount: buttons.length,
        separatorBuilder: (_, _) =>
            const SizedBox.square(dimension: AppDesign.spaceXs),
        itemBuilder: (_, index) {
          final (:place, :button) = buttons[index];
          return SizedBox(
            width: across ? CustomButtonMetrics.width : null,
            height: across ? null : AppDesign.touchTarget,
            child: CustomButtonKey(
              key: ValueKey(button.id),
              controller: controller,
              button: button,
              onEdit: !edit.active || edit.pointing
                  ? null
                  : (anchor) =>
                        showButtonOptions(anchor, controller, place, button),
            ),
          );
        },
      ),
    );
  }
}

/// The button of a strip. In an edit an empty place shows that one fits.
class StripButtonCell extends StatelessWidget {
  final MixerController controller;
  final MixerChannel channel;
  final bool editing;
  const StripButtonCell({
    super.key,
    required this.controller,
    required this.channel,
    required this.editing,
  });

  @override
  Widget build(BuildContext context) {
    final button = controller.activeLayer.buttons[channel.key]?.firstOrNull;
    if (button != null) {
      return CustomButtonKey(
        key: ValueKey(button.id),
        controller: controller,
        button: button,
      );
    }
    return editing
        ? Icon(
            Icons.add,
            size: AppDesign.iconSize,
            color: ConsolePalette.of(context).mutedText,
          )
        : const SizedBox.shrink();
  }
}

/// What can be changed about a button.
Future<void> showButtonOptions(
  BuildContext anchor,
  MixerController controller,
  ButtonPlace place,
  CustomButton button,
) async {
  final edit = controller.edit;
  final order = edit.buttonsAt(place);
  final index = order.indexWhere((other) => other.id == button.id);
  PopupMenuItem<VoidCallback> item(
    String label,
    VoidCallback action, {
    bool? on,
  }) => PopupMenuItem(
    value: action,
    child: Row(
      children: [
        Expanded(child: Text(label)),
        if (on == true) const Icon(Icons.check),
      ],
    ),
  );
  final action = await showAnchoredMenu<VoidCallback>(anchor, [
    if (button.action.kind.switches) ...[
      item(
        'Toggle',
        () => edit.holdButton(place, button, false),
        on: !button.hold,
      ),
      item(
        'Only while held',
        () => edit.holdButton(place, button, true),
        on: button.hold,
      ),
    ],
    item('Change', () => edit.point(place, replaces: button)),
    if (index > 0)
      item('Move back', () => edit.sortButton(place, button.id, index - 1)),
    if (index >= 0 && index + 1 < order.length)
      item('Move forward', () => edit.sortButton(place, button.id, index + 1)),
    if (place.sidebar || place.strip == pageButtons)
      item(
        place.sidebar ? 'Move to this page' : 'Move to the sidebar',
        () => edit.moveButton(place, button),
      ),
    item('Remove', () => edit.removeButton(place, button)),
  ]);
  if (edit.active) action?.call();
}

/// Everything a button can do that is not a strip, for what cannot be tapped
/// on the screen.
Future<void> showButtonActions(
  BuildContext anchor,
  MixerController controller,
) async {
  final store = controller.store;
  final targets = controller.buttonTargets?.targets ?? const <ButtonTarget>[];
  List<ButtonAction> of(ButtonKind kind) => [
    for (final target in targets)
      if (target.kind == kind) ButtonAction(kind, target.key, target.name),
  ];
  final groups = <(String, List<ButtonAction>)>[
    (
      'Mute groups',
      [
        for (var g = 0; g < controller.muteGroupCount; g++)
          ButtonAction(
            ButtonKind.muteGroup,
            '$g',
            controller.muteGroupLabel(g),
          ),
      ],
    ),
    (
      'Pages',
      [
        for (final (:key, :page) in controller.pages)
          ButtonAction(ButtonKind.page, key, page.name),
      ],
    ),
    (
      'Mixes',
      [
        for (final row in store.busRows)
          ButtonAction(ButtonKind.mix, row.id, row.name),
      ],
    ),
    ('Effects on and off', of(ButtonKind.effect)),
    ('Tap tempo', of(ButtonKind.tap)),
    ('Snapshots', of(ButtonKind.snapshot)),
    ('Scenes', of(ButtonKind.scene)),
  ];
  final chosen = await showAnchoredPopover<ButtonAction>(
    anchor,
    (_) => _ActionList([
      for (final group in groups)
        if (group.$2.isNotEmpty) group,
    ]),
  );
  if (chosen != null) controller.edit.choose(chosen);
}

/// First the kinds, then what there is of one.
class _ActionList extends StatefulWidget {
  final List<(String, List<ButtonAction>)> groups;
  const _ActionList(this.groups);

  @override
  State<_ActionList> createState() => _ActionListState();
}

class _ActionListState extends State<_ActionList> {
  (String, List<ButtonAction>)? _open;

  Widget _row(
    String label,
    VoidCallback onTap, {
    IconData? icon,
    Widget? end,
  }) => ConsoleButton(
    label: label,
    variant: ConsoleButtonVariant.quiet,
    alignment: end == null
        ? MainAxisAlignment.start
        : MainAxisAlignment.spaceBetween,
    leading: icon == null ? null : Icon(icon),
    trailing: end,
    onPressed: onTap,
  );

  @override
  Widget build(BuildContext context) {
    final open = _open;
    return ListView.builder(
      key: ValueKey(open?.$1),
      shrinkWrap: true,
      primary: false,
      padding: const EdgeInsets.all(AppDesign.spaceSm),
      itemCount: open == null ? widget.groups.length : open.$2.length + 1,
      itemBuilder: (context, index) {
        if (open == null) {
          final group = widget.groups[index];
          return _row(
            group.$1,
            () => setState(() => _open = group),
            end: const Icon(Icons.chevron_right),
          );
        }
        if (index == 0) {
          return _row(
            open.$1,
            () => setState(() => _open = null),
            icon: Icons.arrow_back,
          );
        }
        final action = open.$2[index - 1];
        return _row(action.name, () => Navigator.pop(context, action));
      },
    );
  }
}

/// On a strip while a button is being placed: tap the strip it goes on, or the
/// key it should press.
class StripPointOverlay extends StatelessWidget {
  final MixerController controller;
  final MixerChannel channel;

  /// Mute and Solo, where the strip shows them.
  final Map<ButtonKind, Rect> keys;
  const StripPointOverlay({
    super.key,
    required this.controller,
    required this.channel,
    required this.keys,
  });

  void _choose(ButtonKind kind) => controller.edit.choose(
    ButtonAction(
      kind,
      channel.master ? controller.store.masterProcessingTarget : channel.key,
      channel.name,
    ),
  );

  Future<void> _menu(BuildContext anchor) async {
    final kind = await showAnchoredMenu<ButtonKind>(anchor, [
      for (final kind in [
        ButtonKind.mute,
        if (!channel.master || controller.store.showMasterSolo) ButtonKind.solo,
      ])
        PopupMenuItem(
          value: kind,
          child: Text('${kind.label} ${channel.name}'),
        ),
    ]);
    if (kind != null) _choose(kind);
  }

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    Widget target(String label, VoidCallback onTap, {Widget? child}) =>
        Semantics(
          button: true,
          label: label,
          excludeSemantics: true,
          onTap: onTap,
          child: MouseRegion(
            cursor: SystemMouseCursors.click,
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onTap: onTap,
              child: child ?? const SizedBox.expand(),
            ),
          ),
        );
    DecoratedBox frame({Widget? child}) => DecoratedBox(
      decoration: BoxDecoration(
        borderRadius: AppDesign.radius,
        border: Border.all(color: p.accent, width: 2),
      ),
      child: child ?? const SizedBox.expand(),
    );
    if (controller.edit.pointsAtStrip) {
      if (channel.master) {
        return ColoredBox(color: p.background.withValues(alpha: .5));
      }
      return target(
        'Button on ${channel.name}',
        () => controller.edit.point((sidebar: false, strip: channel.key)),
        child: Padding(
          padding: const EdgeInsets.all(AppDesign.spaceXs),
          child: frame(
            child: Center(
              child: Icon(Icons.add, size: AppDesign.space2xl, color: p.accent),
            ),
          ),
        ),
      );
    }
    return Stack(
      children: [
        Positioned.fill(
          child: Builder(
            builder: (anchor) =>
                target('Choose on ${channel.name}', () => _menu(anchor)),
          ),
        ),
        for (final MapEntry(key: kind, value: rect) in keys.entries)
          Positioned.fromRect(
            rect: rect,
            child: target(
              '${kind.label} ${channel.name}',
              () => _choose(kind),
              child: Padding(
                padding: const EdgeInsets.all(AppDesign.spaceXs / 2),
                child: frame(),
              ),
            ),
          ),
      ],
    );
  }
}
