import 'dart:async';

import 'package:flutter/semantics.dart' show SemanticsService;
import 'package:flutter/foundation.dart' show defaultTargetPlatform;
import 'package:flutter/scheduler.dart';
import 'package:material_ui/material_ui.dart';

import '../../design.dart';
import '../../palette.dart';
import '../controls/console_button.dart';
import '../controls/console_icon_button.dart';
import '../text/console_text.dart';
import 'console_dialogs.dart';

/// Something the operator should know: what happened in one short sentence,
/// and at most one button with the next step.
class ConsoleNotice {
  final String message;
  final IconData icon;

  /// Something failed, rather than news.
  final bool problem;
  final String? action;
  final VoidCallback? onAction;

  const ConsoleNotice(
    this.message, {
    this.icon = Icons.info_outline,
    this.problem = false,
    this.action,
    this.onAction,
  });

  const ConsoleNotice._problem(
    this.message,
    this.icon, {
    this.action,
    this.onAction,
  }) : problem = true;

  ConsoleNotice.mixerNotFound(String name, {VoidCallback? retry})
    : this._problem(
        '$name did not answer. Check that it is on and on this network.',
        Icons.search_off,
        action: retry == null ? null : 'Try again',
        onAction: retry,
      );

  const ConsoleNotice.networkLost({VoidCallback? retry})
    : this._problem(
        'This device is not on a network. Check Wi-Fi.',
        Icons.wifi_off,
        action: retry == null ? null : 'Try again',
        onAction: retry,
      );

  ConsoleNotice.connectionLost(String name, {VoidCallback? reconnect})
    : this._problem(
        'The connection to $name was lost.',
        Icons.link_off,
        action: reconnect == null ? null : 'Reconnect',
        onAction: reconnect,
      );

  /// The control is back at the value the mixer has.
  ConsoleNotice.refused(String control, {String? reason})
    : this._problem(
        reason == null
            ? 'The mixer did not accept $control. Its old value is back.'
            : '$control went back: $reason',
        Icons.undo,
      );

  ConsoleNotice.noAccess(String control)
    : this._problem(
        '$control is not open to you. Access is given on the computer.',
        Icons.lock_outline,
      );

  ConsoleNotice.unavailable(String control)
    : this._problem('This mixer has no $control.', Icons.block);

  ConsoleNotice.unreadableFile(String name, {VoidCallback? choose})
    : this._problem(
        '$name could not be read.',
        Icons.insert_drive_file_outlined,
        action: choose == null ? null : 'Choose another',
        onAction: choose,
      );
}

/// Something that lies in the place of the notices for as long as it lasts,
/// such as the progress of a recall with its Stop. Each [ConsoleNoticeSlot]
/// under it shows it.
class ConsoleBarCover extends InheritedWidget {
  final Widget cover;
  const ConsoleBarCover({super.key, required this.cover, required super.child});

  /// [child] with the cover over it.
  static Widget over(
    BuildContext context,
    Widget child, {
    BorderRadius corners = BorderRadius.zero,
  }) {
    final cover = context
        .dependOnInheritedWidgetOfExactType<ConsoleBarCover>()
        ?.cover;
    return cover == null
        ? child
        : Stack(
            fit: StackFit.passthrough,
            children: [
              child,
              Positioned.fill(
                child: ClipRRect(borderRadius: corners, child: cover),
              ),
            ],
          );
  }

  @override
  bool updateShouldNotify(ConsoleBarCover old) => old.cover != cover;
}

/// Marks the place where notices appear: over the readout or the name in a
/// toolbar, so they move nothing and cover neither a fader nor a key that is
/// needed meanwhile. The last one shown wins.
class ConsoleNoticeSlot extends StatefulWidget {
  final Widget child;

  /// Of the notice, where the place has round corners.
  final BorderRadius corners;
  const ConsoleNoticeSlot({
    super.key,
    this.corners = BorderRadius.zero,
    required this.child,
  });

  static final _slots = <_ConsoleNoticeSlotState>[];
  static final _moved = ValueNotifier(0);

  /// Where notices go in [overlay], or null without a toolbar on screen.
  static (Rect, BorderRadius)? _place(RenderBox overlay) {
    for (final slot in _slots.reversed) {
      final box = slot.mounted ? slot.context.findRenderObject() : null;
      if (box is RenderBox &&
          box.attached &&
          box.hasSize &&
          slot._route?.isActive != false) {
        return (
          box.localToGlobal(Offset.zero, ancestor: overlay) & box.size,
          slot.widget.corners,
        );
      }
    }
    return null;
  }

  @override
  State<ConsoleNoticeSlot> createState() => _ConsoleNoticeSlotState();
}

class _ConsoleNoticeSlotState extends State<ConsoleNoticeSlot> {
  ModalRoute<Object?>? _route;

  @override
  void initState() {
    super.initState();
    ConsoleNoticeSlot._slots.add(this);
    _announce();
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _route = ModalRoute.of(context);
    MediaQuery.sizeOf(context);
    _announce();
  }

  /// Its place is known once this frame is laid out.
  void _announce() => SchedulerBinding.instance.addPostFrameCallback(
    (_) => ConsoleNoticeSlot._moved.value++,
  );

  @override
  void dispose() {
    ConsoleNoticeSlot._slots.remove(this);
    _announce();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) =>
      ConsoleBarCover.over(context, widget.child, corners: widget.corners);
}

final _shown = Expando<VoidCallback>();

/// Shows [notice] for a few seconds in the place of the toolbar. A new one
/// takes the place of the one before. The result closes it. With [until] it
/// also goes as soon as [until] says so, asked again on each change of [on].
VoidCallback showConsoleNotice(
  BuildContext context,
  ConsoleNotice notice, {
  Listenable? on,
  bool Function()? until,
}) {
  final overlay = Overlay.of(context, rootOverlay: true);
  _shown[overlay]?.call();
  Timer? timer;
  var closed = false;
  late final OverlayEntry entry;
  late final VoidCallback check;
  void dismiss() {
    if (closed) return;
    closed = true;
    timer?.cancel();
    on?.removeListener(check);
    entry.remove();
    entry.dispose();
    _shown[overlay] = null;
  }

  check = () {
    if (until?.call() ?? false) dismiss();
  };
  entry = OverlayEntry(
    builder: (context) => ValueListenableBuilder(
      valueListenable: ConsoleNoticeSlot._moved,
      builder: (context, _, _) {
        final area = overlay.context.findRenderObject();
        final safe = MediaQuery.viewPaddingOf(context);
        final width = MediaQuery.sizeOf(context).width;
        final (place, corners) =
            (area is RenderBox && area.hasSize
                ? ConsoleNoticeSlot._place(area)
                : null) ??
            (
              Rect.fromLTWH(0, safe.top, width, AppDesign.toolbarCompactHeight),
              BorderRadius.zero,
            );
        return Positioned.fromRect(
          rect: place,
          child: _NoticeView(
            notice: notice,
            corners: corners,
            dismiss: dismiss,
          ),
        );
      },
    ),
  );
  _shown[overlay] = dismiss;
  // There a live region says nothing.
  if (defaultTargetPlatform == TargetPlatform.iOS ||
      defaultTargetPlatform == TargetPlatform.macOS) {
    unawaited(
      SemanticsService.sendAnnouncement(
        View.of(context),
        notice.message,
        Directionality.of(context),
      ),
    );
  }
  overlay.insert(entry);
  on?.addListener(check);
  timer = Timer(Duration(seconds: notice.onAction == null ? 6 : 10), dismiss);
  return dismiss;
}

/// Says why a grey control cannot be used when it is tapped, for as long as
/// that is so.
class ConsoleReasonTap extends StatelessWidget {
  final String? reason;
  final Widget child;
  const ConsoleReasonTap({
    super.key,
    required this.reason,
    required this.child,
  });

  @override
  Widget build(BuildContext context) => ConsoleReason(
    reason: reason,
    builder: (context, say) => GestureDetector(
      excludeFromSemantics: true,
      behavior: say == null ? null : HitTestBehavior.opaque,
      onTap: say,
      child: child,
    ),
  );
}

/// The same for a control with a tap of its own: it gets what says [reason],
/// or null without one.
class ConsoleReason extends StatefulWidget {
  final String? reason;
  final Widget Function(BuildContext context, VoidCallback? say) builder;
  const ConsoleReason({super.key, required this.reason, required this.builder});

  @override
  State<ConsoleReason> createState() => _ConsoleReasonState();
}

class _ConsoleReasonState extends State<ConsoleReason> {
  VoidCallback? _dismiss;

  @override
  void didUpdateWidget(ConsoleReason oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.reason != widget.reason) _close();
  }

  @override
  void dispose() {
    _close();
    super.dispose();
  }

  void _close() {
    _dismiss?.call();
    _dismiss = null;
  }

  @override
  Widget build(BuildContext context) {
    final reason = widget.reason;
    return widget.builder(
      context,
      reason == null
          ? null
          : () => _dismiss = showConsoleNotice(
              context,
              ConsoleNotice(reason, icon: Icons.block, problem: true),
            ),
    );
  }
}

class _NoticeView extends StatelessWidget {
  final ConsoleNotice notice;
  final BorderRadius corners;
  final VoidCallback dismiss;
  const _NoticeView({
    required this.notice,
    required this.corners,
    required this.dismiss,
  });

  /// As many lines as [height] has room for.
  static int _lines(BuildContext context, double height) =>
      (height /
              MediaQuery.textScalerOf(context)
                  .scale(AppDesign.smallLabel * 1.2))
          .floor()
          .clamp(1, 9);

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final ink = notice.problem ? p.onErrorContainer : p.text;
    Widget text(int lines) => Semantics(
      liveRegion: true,
      child: InkWell(
        // The whole sentence, where it does not fit.
        onTap: () {
          showConsoleDialog<void>(
            context,
            builder: (_) =>
                ConsoleDialog(title: 'Message', message: notice.message),
          );
          dismiss();
        },
        child: Text(
          notice.message,
          style: consoleTextStyle(
            context,
            ConsoleTextRole.smallLabel,
          ).copyWith(color: ink),
          maxLines: lines,
          overflow: TextOverflow.ellipsis,
        ),
      ),
    );
    final icon = Icon(notice.icon, size: AppDesign.iconSize, color: ink);
    final action = switch (notice.action) {
      final label? => ConsoleButton(
        label: label,
        size: ConsoleButtonSize.compact,
        onPressed: () {
          dismiss();
          notice.onAction?.call();
        },
      ),
      null => null,
    };
    final close = ConsoleIconButton(
      label: 'Dismiss message',
      onPressed: dismiss,
      child: Icon(Icons.close, size: AppDesign.iconSize, color: ink),
    );
    return Material(
      color: notice.problem ? p.errorContainer : p.notice,
      shape: corners == BorderRadius.zero
          ? Border(bottom: BorderSide(color: p.line))
          : RoundedRectangleBorder(
              borderRadius: corners,
              side: BorderSide(color: p.line),
            ),
      child: LayoutBuilder(
        builder: (context, box) =>
            box.maxWidth < AppDesign.touchTarget * 6 &&
                box.maxHeight >= AppDesign.touchTarget * 1.8
            ? Padding(
                padding: const EdgeInsets.all(AppDesign.spaceXs),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    Expanded(
                      child: LayoutBuilder(
                        builder: (context, room) =>
                            text(_lines(context, room.maxHeight)),
                      ),
                    ),
                    Row(
                      children: [
                        Expanded(
                          child: Align(
                            alignment: Alignment.centerLeft,
                            child: action == null
                                ? icon
                                : FittedBox(
                                    fit: BoxFit.scaleDown,
                                    child: action,
                                  ),
                          ),
                        ),
                        close,
                      ],
                    ),
                  ],
                ),
              )
            : Padding(
                padding: const EdgeInsets.only(left: AppDesign.spaceMd),
                child: Row(
                  spacing: AppDesign.spaceSm,
                  children: [
                    if (action == null ||
                        box.maxWidth >= AppDesign.touchTarget * 6)
                      icon,
                    Expanded(
                      child: text(_lines(context, box.maxHeight).clamp(1, 3)),
                    ),
                    ?action,
                    close,
                  ],
                ),
              ),
      ),
    );
  }
}
