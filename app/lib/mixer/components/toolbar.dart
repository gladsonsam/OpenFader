
import '../design.dart';
import 'channel_choice.dart';
import 'layout_panel.dart';
import '../../core/selected_control_readout.dart';
import '../../core/channel_views.dart' show ParameterStepValues;

import 'package:flutter/services.dart' show LogicalKeyboardKey;
import 'package:material_ui/material_ui.dart';

import '../controller.dart';
import '../../u4law.dart';

import '../../ui/console.dart';
import '../surface_layout.dart' show BarItem;
import 'bar_keys.dart';
import 'bar_status.dart';
import '../geometry.dart';
import 'hold_to_edit.dart';
import 'monitor_group.dart' show showMonitorGroups;
import 'nameplate.dart' show mixerPageColor;
import 'not_live.dart';

class MixerToolbar extends StatelessWidget {
  final MixerController controller;
  final BarActions actions;

  /// Back navigation through the top-left brand button.
  final VoidCallback? onHome;
  final String homeLabel;
  final Widget? readoutContent;

  /// Keys that are there while something runs or waits. They stand beside the
  /// readout and never over it.
  final Widget? signs;

  /// A key of its own while something has to be in reach.
  final Widget? alert;
  final bool compact;

  /// Stacked for the sidebar in place of a bar over the strips.
  final bool side;

  /// What stands under it in the sidebar and has to stay in sight.
  final double below;

  /// In the place of the value in use, over a page that is not live.
  final BarStatusSource? status;
  const MixerToolbar({
    super.key,
    this.status,
    this.side = false,
    this.below = 0,
    required this.controller,
    required this.actions,
    this.onHome,
    this.homeLabel = 'Mixer',
    this.readoutContent,
    this.signs,
    this.alert,
    required this.compact,
  });

  ValueChanged<MixerDestination> get onNavigate => actions.onNavigate;

  /// What goes on in the background, at the end of the readout. The keys show it
  /// where that has no room.
  Widget? get _lane =>
      compact || actions.activity == null && actions.access == null
      ? null
      : _ActivityLane(actions.activity, actions.access);
  String? get pageTitle => actions.pageTitle;

  Widget _key(BarItem item) => BarKey(
    item,
    // A talkback that is held goes on when a key comes beside it.
    key: ValueKey(item),
    controller: controller,
    actions: actions,
    badge: compact || side,
  );

  List<BarItem> _items(BuildContext context) {
    final size = MediaQuery.sizeOf(context);
    final shown = actions.shown(
      controller.surface.bar(rail: BarMetrics.hasSidebar(size)),
    );
    final items = BarItem.fit(shown, BarMetrics.room(size, below: below));
    if (!side || alert == null || items.length < 2) return items;
    // In the sidebar the alert takes the place of the last row, so that
    // nothing under it moves.
    return BarItem.fit(shown, (items.length - 2).clamp(1, items.length));
  }

  /// While a channel is soloed there is always a key to clear it.
  bool _soloShows(BuildContext context) =>
      controller.hasSolo &&
      !actions.absent.contains(BarItem.solo) &&
      !BarMetrics.keys(
        controller.surface,
        actions,
        MediaQuery.sizeOf(context),
      ).contains(BarItem.solo);

  /// Puts the levels back on the faders, on every page of the mixer.
  Widget? _leaveGain() =>
      !controller.gainOnFaders || pageTitle != null || readoutContent != null
      ? null
      : ConsoleIconButton(
          label: 'Leave gain',
          onPressed: controller.endGain,
          child: const Icon(Icons.close),
        );

  /// Without the sidebar the bar shows the open page and opens the others.
  static bool _paged(BuildContext context) =>
      MediaQuery.sizeOf(context).width < AppDesign.mixerRailBreakpoint;

  Widget _side(BuildContext context, [BarStatus? status]) {
    Widget still(Widget child) =>
        status == null ? child : NotLive.still(context, child);
    final away = pageTitle != null || readoutContent != null;
    final leave = _leaveGain();
    final page = switch (away ? null : _page(named: true)) {
      final page? => SizedBox(
        height: AppDesign.touchTarget,
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Expanded(child: page),
            // One place for both. It is rare that they come together.
            ConstrainedBox(
              constraints: const BoxConstraints(
                maxWidth: AppDesign.touchTarget,
              ),
              child: FittedBox(
                fit: BoxFit.scaleDown,
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [?leave, if (status == null) ?signs],
                ),
              ),
            ),
          ],
        ),
      ),
      null => null,
    };
    final under =
        status == null && page == null && readoutContent == null;
    return MixerSideFrame(
      onHome: status == null ? onHome : status.onLeave,
      homeLabel: status == null ? homeLabel : 'Connections',
      keys: [
        for (final item in _items(context)) still(_key(item)),
        // The keys while channels are chosen need two rows here.
        if (controller.choice.active && _items(context).length < 2) ...[
          const _NoKey(),
          const _NoKey(),
        ],
      ],
      mark: status == null && controller.prepared
          ? const PreparedShowMark(wide: true)
          : null,
      alert: alert,
      page: page == null ? null : still(page),
      // Without a page to choose it is two keys high. The signs take the lower
      // one, or stand beside a name over a value, which needs both.
      readout: _overSigns(under ? signs : null,
          _besideKeys(context, page == null ? leave : null,
              under || page != null || status != null ? null : signs, Stack(
                  fit: StackFit.expand,
                  children: [
                    if (status != null)
                      MixerSideConnecting(status.name)
                    else if (readoutContent case final content?)
                      content
                    else if (pageTitle case final title?)
                      Center(
                        child: Semantics(header: true, child: ConsoleFitText(
                          [title],
                          wrap: true,
                          style: mixerType(
                            context,
                            AppDesign.controlLabel,
                            weight: FontWeight.w600,
                          ),
                        )),
                      )
                    else
                      ValueListenableBuilder<MixerReadoutFocus>(
                        valueListenable: controller.readoutFocus,
                        builder: (context, focus, _) => _level(context, focus),
                      ),
                    if (status == null && _silent)
                      MixerSilentLane(
                        wide: true,
                        compact: true,
                        onTap: () => onNavigate(MixerDestination.connect),
                      ),
                  ],
                ))),
    );
  }

  static Widget _overSigns(Widget? signs, Widget readout) => signs == null
      ? readout
      : Column(
          children: [
            Expanded(child: readout),
            FittedBox(fit: BoxFit.scaleDown, child: signs),
          ],
        );

  /// The keys stand in the readout, so that nothing below it moves.
  Widget _besideKeys(
    BuildContext context,
    Widget? leave,
    Widget? signs,
    Widget readout,
  ) {
    final keys = [if (_soloShows(context)) _key(BarItem.solo), ?leave, ?signs];
    return keys.isEmpty
        ? readout
        : Row(
            children: [
              Expanded(child: readout),
              FittedBox(
                fit: BoxFit.scaleDown,
                child: Column(mainAxisSize: MainAxisSize.min, children: keys),
              ),
            ],
          );
  }

  bool get _silent =>
      controller.connected && controller.store.engine.mixerSilent;

  /// Nothing where there is no other page to open.
  Widget? _page({bool named = false}) => switch (controller.spill) {
    final spill? => _SpillButton(
      controller,
      spill,
      style: named ? _PageKeyStyle.tile : _PageKeyStyle.icon,
    ),
    null when controller.shownPages.length > 1 => _PageButton(
      controller,
      named: named,
    ),
    null => null,
  };

  /// The open page or group, where it is not the full list.
  String? get _pageName =>
      controller.spillName ??
      (controller.onFullPage ? null : controller.activeLayer.name);

  /// The value in use under its name, or what is wrong.
  Widget _level(
    BuildContext context,
    MixerReadoutFocus focus, {
    bool beside = false,
  }) {
    if (controller.error.isNotEmpty) return _issue(context);
    final channel = controller.readoutChannel;
    return _SelectedLevel(
      controller: controller,
      channel: channel,
      control: focus.control,
      compact: true,
      beside: beside,
      page: beside ? _pageName : null,
      caption: channel == null
          ? null
          : focus.control == MixerReadoutControl.volume
          ? [_targetLabel(channel), channel.number]
          : [
              for (final name in [_targetLabel(channel), channel.number])
                '$name ${_controlLabel(focus.control)}',
              _controlLabel(focus.control),
            ],
    );
  }

  Widget _issue(BuildContext context) => ConsoleIconButton(
    label: 'Connection issue',
    onPressed: () async {
      final openConnections = await showConsoleChoice<bool>(
        context,
        title: 'Connection issue',
        message: controller.error,
        actions: const [
          ConsoleDialogAction(
            label: 'Close',
            value: false,
            variant: ConsoleButtonVariant.quiet,
          ),
          ConsoleDialogAction(
            label: 'Connections',
            value: true,
            variant: ConsoleButtonVariant.primary,
          ),
        ],
      );
      if (context.mounted && openConnections == true) {
        onNavigate(MixerDestination.connect);
      }
    },
    child: Icon(Icons.info_outline, color: ConsolePalette.of(context).over),
  );

  @override
  Widget build(BuildContext context) {
    if (status case final status?) {
      if (side) {
        return MixerSideStatus(
          source: status,
          bar: (status) => _side(context, status),
        );
      }
      return MixerStatusBar(
        source: status,
        compact: compact,
        page: _paged(context) ? _page() : null,
        over: _pageName ?? 'Mixer',
        keys: [for (final item in _items(context)) _key(item)],
      );
    }
    final instead = pageTitle != null || readoutContent != null
        ? null
        : controller.choice.active
        ? ChoiceBar(
            controller: controller,
            compact: compact,
            side: side,
            onSettings: !actions.sharedSettings
                ? null
                : () {
                    controller.choice.openSettings();
                    onNavigate(MixerDestination.channel);
                  },
          )
        : controller.edit.active
        ? LayoutEditBar(controller: controller, compact: compact, side: side)
        : null;
    if (instead != null) {
      // The parts of the edit take the place of the sidebar under it.
      if (!side || controller.edit.active && !controller.edit.pointing) {
        return instead;
      }
      // As tall as the keys it lies over, so nothing under them moves.
      return Stack(
        children: [
          Visibility(
            visible: false,
            maintainState: true,
            maintainAnimation: true,
            maintainSize: true,
            child: _side(context),
          ),
          Positioned.fill(child: instead),
        ],
      );
    }
    final readout = ValueListenableBuilder<MixerReadoutFocus>(
      valueListenable: controller.readoutFocus,
      builder: (context, focus, _) {
        final channel = controller.readoutChannel;
        if (readoutContent == null && pageTitle == null && _paged(context)) {
          return Row(
            children: [
              if (_page() case final page?) ...[
                SizedBox(width: AppDesign.touchTarget, child: page),
                Container(
                  width: 1,
                  height: AppDesign.space2xl,
                  margin: const EdgeInsets.only(right: AppDesign.spaceMd),
                  color: ConsolePalette.of(context).line,
                ),
              ],
              Expanded(flex: 7, child: _level(context, focus, beside: true)),
              if (_lane case final lane?) Expanded(flex: 3, child: lane),
            ],
          );
        }
        if (readoutContent case final content?) {
          return Row(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Expanded(flex: 7, child: content),
              if (_lane case final lane?) Expanded(flex: 3, child: lane),
            ],
          );
        }
        return pageTitle != null
                ? Row(
                    children: [
                      Expanded(
                        child: Align(
                          alignment: Alignment.centerLeft,
                          child: Semantics(header: true, child: ConsoleShrink(child: Text(
                            pageTitle!,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: mixerType(
                              context,
                              compact
                                  ? AppDesign.compactParameterValue
                                  : AppDesign.parameterValue,
                              weight: FontWeight.w600,
                            ),
                          ))),
                        ),
                      ),
                      if (_lane case final lane?)
                        Expanded(child: lane)
                      else if (!compact && !controller.noMixer)
                        Expanded(
                          child: Align(
                            alignment: Alignment.centerRight,
                            child: ConsoleButton(
                              variant: ConsoleButtonVariant.quiet,
                              accent: ConsolePalette.of(context).mutedText,
                              alignment: MainAxisAlignment.end,
                              padding: ConsoleButtonPadding.none,
                              onPressed: () =>
                                  onNavigate(MixerDestination.connect),
                              label: controller.connected
                                  ? controller.connectionDisplayName
                                  : 'Disconnected',
                            ),
                          ),
                        ),
                    ],
                  )
                : Row(
                    children: [
                      // Equal constrained side lanes keep the numeric value centered
                      // in the box on both layouts. Long names stay in the left lane.
                      if (controller.spill case final spill?)
                        Expanded(child: _SpillButton(controller, spill))
                      else
                        // The level beside it tells the same names.
                        Expanded(
                          child: ExcludeSemantics(child: GestureDetector(
                            onTap: channel == null || channel.master
                                ? null
                                : () {
                                    controller.select(channel);
                                    if (!controller.opens(channel)) return;
                                    onNavigate(MixerDestination.channel);
                                  },
                            behavior: HitTestBehavior.opaque,
                            child: _readoutLabels(
                              context,
                              channel == null
                                  ? controller.connected
                                        ? 'No channel selected'
                                        : 'Connecting…'
                                  : _targetLabel(channel),
                              _controlLabel(
                                focus.control,
                                sendMix: channel?.master == false
                                    ? controller.sendsOnFadersBusName
                                    : null,
                              ),
                              compact,
                            ),
                          )),
                        ),
                      Expanded(
                        child: Center(
                          child: _SelectedLevel(
                            controller: controller,
                            channel: channel,
                            control: focus.control,
                            compact: compact,
                          ),
                        ),
                      ),
                      Expanded(
                        child: controller.error.isNotEmpty || _lane != null
                            ? Row(
                                mainAxisAlignment: MainAxisAlignment.end,
                                children: [
                                  if (controller.error.isNotEmpty)
                                    _issue(context),
                                  if (_lane case final lane?)
                                    Flexible(child: lane),
                                ],
                              )
                            : !compact &&
                                  controller.connected &&
                                  !controller.noMixer
                            ? Semantics(
                                button: true,
                                label:
                                    'Connected to ${controller.connectionDisplayName}',
                                onTap: () =>
                                    onNavigate(MixerDestination.connect),
                                excludeSemantics: true,
                                child: InkWell(
                                  onTap: () =>
                                      onNavigate(MixerDestination.connect),
                                  child: Align(
                                    alignment: Alignment.centerRight,
                                    child: FittedBox(
                                      fit: BoxFit.scaleDown,
                                      child: _MixerConnectionStatus(
                                        controller: controller,
                                        compact: compact,
                                      ),
                                    ),
                                  ),
                                ),
                              )
                            : const SizedBox.shrink(),
                      ),
                    ],
                  );
      },
    );
    if (side) return _side(context);
    final leave = _leaveGain();
    return MixerBarFrame(
      compact: compact,
      onHome: onHome,
      homeLabel: homeLabel,
      startsWithKey:
          readoutContent == null &&
          pageTitle == null &&
          _paged(context) &&
          _page() != null,
      endKey: leave,
      mark: controller.prepared ? PreparedShowMark(compact: compact) : null,
      readout: Stack(
        fit: StackFit.expand,
        children: [
          readout,
          if (_silent)
            MixerSilentLane(
              compact: compact,
              onTap: () => onNavigate(MixerDestination.connect),
            ),
        ],
      ),
      signs: signs,
      actions: [
        // First, so that the others stay where they are.
        ?alert,
        if (_soloShows(context)) _key(BarItem.solo),
        for (final item in _items(context)) _key(item),
      ],
    );
  }
}

/// Beside a page instead of over it, on a phone on its side.
class MixerSideBar extends StatelessWidget {
  final bool left;
  final Widget Function(BoxConstraints box) bar;
  final Widget child;
  const MixerSideBar({
    super.key,
    required this.left,
    required this.bar,
    required this.child,
  });

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) {
      final side = SizedBox(
        width: MixerGeometry.mixerRailWidth(box.maxWidth),
        child: Material(
          color: ConsolePalette.of(context).railSurface,
          child: SafeArea(left: false, right: false, child: bar(box)),
        ),
      );
      return Row(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (left) side,
          Expanded(
            key: const ValueKey('page'),
            child: SafeArea(left: false, right: false, child: child),
          ),
          if (!left) side,
        ],
      );
    },
  );
}

/// The keys in pairs, and under them what is in use.
class MixerSideFrame extends StatelessWidget {
  final VoidCallback? onHome;
  final String homeLabel;

  /// As in [MixerBarFrame].
  final IconData? homeIcon;
  final List<Widget> keys;

  /// As in [MixerBarFrame], in a row of its own.
  final Widget? mark;

  /// As in [MixerToolbar], in a row of its own.
  final Widget? alert;

  /// Over the readout, where there is a choice of pages.
  final Widget? page;
  final Widget readout;
  const MixerSideFrame({
    super.key,
    required this.onHome,
    required this.homeLabel,
    this.homeIcon,
    required this.keys,
    this.mark,
    this.alert,
    this.page,
    required this.readout,
  });

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.all(AppDesign.spaceXs),
    child: Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceXs,
      children: [
        for (final keys in pairs([
          _BrandButton(onHome: onHome, label: homeLabel, icon: homeIcon),
          ...keys,
        ]))
          Row(
            mainAxisAlignment: MainAxisAlignment.spaceEvenly,
            children: [
              keys.first,
              keys.length > 1 ? keys.last : const _NoKey(),
            ],
          ),
        ?alert,
        ?mark,
        // Notices lie here, so that every key stays free.
        ConsoleNoticeSlot(
          corners: ConsoleSections.corners,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            spacing: AppDesign.spaceXs,
            children: [
              // The open page opens the others, the value in use can be typed.
              if (page case final page?) ConsoleSections(children: [page]),
              ConsoleSections(
                children: [
                  Container(
                    // As tall with one page as with many, so that the keys of
                    // an edit fit over it and nothing below has two places.
                    height: page == null
                        ? AppDesign.touchTarget * 2 + AppDesign.spaceXs
                        : AppDesign.touchTarget,
                    padding: const EdgeInsets.symmetric(
                      horizontal: AppDesign.spaceSm,
                    ),
                    child: readout,
                  ),
                ],
              ),
            ],
          ),
        ),
      ],
    ),
  );
}

/// The side bar over a page that is not live. Two keys and a few words need
/// the whole height, whatever is under them.
class MixerSideStatus extends StatelessWidget {
  final BarStatusSource source;
  final Widget Function(BarStatus status) bar;
  const MixerSideStatus({super.key, required this.source, required this.bar});

  @override
  Widget build(BuildContext context) => ValueListenableBuilder(
        valueListenable: source.at,
        builder: (context, at, _) {
          final status = at ?? const BarStatus(name: '');
          return Stack(
            children: [
              Visibility(
                visible: !status.troubled,
                maintainState: true,
                maintainAnimation: true,
                maintainSize: true,
                child: bar(status),
              ),
              if (status.troubled)
                Positioned.fill(
                  child: Padding(
                    padding: const EdgeInsets.all(AppDesign.spaceXs),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        Expanded(
                          child: BarTrouble(status, align: TextAlign.center),
                        ),
                        for (final key in BarTrouble.keys(status, expand: true))
                          Padding(
                            padding: const EdgeInsets.only(
                              top: AppDesign.spaceXs,
                            ),
                            child: key,
                          ),
                      ],
                    ),
                  ),
                )
              else
                Positioned(
                  left: 0,
                  right: 0,
                  bottom: 0,
                  child: BarProgressLine(source.progress),
                ),
            ],
          );
        },
      );
}

/// The bar over a page that is not live. All of it is where it is on the live
/// page, but for the name of the mixer and what is being done.
class MixerStatusBar extends StatelessWidget {
  final BarStatusSource source;
  final bool compact;

  /// The key that opens other pages, where the bar has it.
  final Widget? page;
  final String over;
  final List<Widget> keys;
  const MixerStatusBar({
    super.key,
    required this.source,
    required this.compact,
    this.page,
    required this.over,
    required this.keys,
  });

  @override
  Widget build(BuildContext context) => ValueListenableBuilder(
    valueListenable: source.at,
    builder: (context, at, _) {
      final status = at ?? const BarStatus(name: '');
      final page = status.troubled ? null : this.page;
      final frame = MixerBarFrame(
        compact: compact,
        onHome: status.onLeave,
        homeLabel: 'Connections',
        startsWithKey: page != null,
        readout: status.troubled
            ? BarTrouble(status)
            : Row(
                children: [
                  if (page != null) ...[
                    SizedBox(
                      width: AppDesign.touchTarget,
                      child: NotLive.still(context, page),
                    ),
                    Container(
                      width: 1,
                      height: AppDesign.space2xl,
                      margin: const EdgeInsets.only(right: AppDesign.spaceMd),
                      color: ConsolePalette.of(context).line,
                    ),
                  ],
                  Expanded(
                    child: Semantics(
                      liveRegion: true,
                      label: 'Connecting to ${status.name}',
                      excludeSemantics: true,
                      child: Row(
                        spacing: AppDesign.spaceSm,
                        children: [
                          Expanded(
                            child: _readoutName(context, over, status.name),
                          ),
                          const BarConnecting(),
                        ],
                      ),
                    ),
                  ),
                ],
              ),
        actions: status.troubled
            ? BarTrouble.keys(status)
            : [for (final key in keys) NotLive.still(context, key)],
      );
      return Stack(
        children: [
          frame,
          if (!status.troubled)
            Positioned(
              left: 0,
              right: 0,
              bottom: 0,
              child: BarProgressLine(source.progress),
            ),
        ],
      );
    },
  );
}

/// The same under each other, for the sidebar.
class MixerSideConnecting extends StatelessWidget {
  final String name;
  const MixerSideConnecting(this.name, {super.key});

  @override
  Widget build(BuildContext context) => Semantics(
    liveRegion: true,
    label: 'Connecting to $name',
    excludeSemantics: true,
    child: Column(
      mainAxisAlignment: MainAxisAlignment.center,
      children: [
        ConsoleFitText(
          [name],
          leastSize: AppDesign.microText,
          style: mixerType(
            context,
            AppDesign.caption,
            color: ConsolePalette.of(context).mutedText,
          ),
        ),
        const BarConnecting(),
      ],
    ),
  );
}

class _NoKey extends StatelessWidget {
  const _NoKey();

  @override
  Widget build(BuildContext context) =>
      const SizedBox.square(dimension: AppDesign.touchTarget);
}

/// Over the end of the readout while the mixer does not answer. The value under
/// it may be old by then.
class MixerSilentLane extends StatelessWidget {
  final bool compact;

  /// Takes the whole readout.
  final bool wide;
  final VoidCallback? onTap;
  const MixerSilentLane({
    super.key,
    required this.compact,
    this.wide = false,
    this.onTap,
  });

  static const text = 'Mixer not answering';

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return Align(
      alignment: Alignment.centerRight,
      child: SizedBox(
        width: wide
            ? double.infinity
            : AppDesign.touchTarget * (compact ? 1.5 : 5),
        height: double.infinity,
        child: Semantics(
          liveRegion: true,
          button: onTap != null,
          label: text,
          excludeSemantics: true,
          onTap: onTap,
          child: Material(
            color: p.panel,
            child: InkWell(
              onTap: onTap,
              child: Row(
                mainAxisAlignment: wide
                    ? MainAxisAlignment.center
                    : MainAxisAlignment.end,
                spacing: AppDesign.spaceSm,
                children: [
                  if (wide || !compact)
                    Icon(
                      Icons.link_off,
                      size: AppDesign.removeIconSize,
                      color: p.amber,
                    ),
                  Flexible(
                    child: Text(
                      text,
                      maxLines: 2,
                      textAlign: wide ? TextAlign.start : TextAlign.end,
                      overflow: TextOverflow.ellipsis,
                      style: mixerType(
                        context,
                        compact ? AppDesign.minorText : AppDesign.body,
                        weight: FontWeight.w600,
                        color: p.amber,
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// In place of the connection at the end of the readout. What waits for somebody
/// is before what goes on, and has its name while it is alone.
class _ActivityLane extends StatelessWidget {
  final BarActivity? activity, access;
  const _ActivityLane(this.activity, this.access);

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) => Row(
      mainAxisAlignment: MainAxisAlignment.end,
      children: [
        if (access case final access?)
          if (activity == null) Flexible(child: _named(access)) else _key(access),
        if (activity case final activity?)
          if (access != null && box.maxWidth < AppDesign.touchTarget * 4)
            _key(activity)
          else
            Flexible(child: _named(activity)),
      ],
    ),
  );

  Widget _key(BarActivity activity) => ConsoleIconButton(
    label: activity.label,
    onPressed: activity.onOpen,
    child: Icon(
      activity.icon,
      size: AppDesign.removeIconSize,
      color: activity.color,
    ),
  );

  Widget _named(BarActivity activity) => Semantics(
    button: true,
    child: InkWell(
      onTap: activity.onOpen,
      child: ConstrainedBox(
        constraints: const BoxConstraints(
          minWidth: AppDesign.touchTarget,
          minHeight: double.infinity,
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          mainAxisAlignment: MainAxisAlignment.end,
          spacing: AppDesign.spaceSm,
          children: [
            Icon(
              activity.icon,
              size: AppDesign.removeIconSize,
              color: activity.color,
            ),
            Flexible(
              child: ConsoleText(
                activity.label,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ),
          ],
        ),
      ),
    ),
  );
}

/// The group on the faders, and the way back to the page.
class _SpillButton extends StatelessWidget {
  final MixerController controller;
  final MixerSpill spill;

  final _PageKeyStyle style;
  const _SpillButton(
    this.controller,
    this.spill, {
    this.style = _PageKeyStyle.row,
  });

  String get _name => controller.spillName ?? '';

  /// An own group can be opened from here. A DCA is set on the mixer.
  VoidCallback? _open(BuildContext context) => switch (spill) {
    MonitorSpill(:final menu) =>
      () => showMonitorGroups(context, controller, menu),
    ControlGroupSpill() => null,
  };

  @override
  Widget build(BuildContext context) => Material(
    color: ConsolePalette.of(context).selected,
    borderRadius: AppDesign.actionCorners,
    child: Semantics(
      button: true,
      excludeSemantics: true,
      label: 'Exit spill of $_name',
      onTap: controller.endSpill,
      child: InkWell(
        borderRadius: AppDesign.actionCorners,
        onTap: controller.endSpill,
        onLongPress: _open(context),
        onSecondaryTap: _open(context),
        child: SizedBox(
          height: AppDesign.touchTarget,
          child: switch (style) {
            _PageKeyStyle.icon => const Icon(
              Icons.close,
              size: AppDesign.iconSize,
            ),
            _PageKeyStyle.tile => _PageTileFace(
              const Icon(Icons.close, size: AppDesign.removeIconSize),
              _name,
            ),
            _PageKeyStyle.row => Padding(
              padding: const EdgeInsets.symmetric(
                horizontal: AppDesign.spaceXs,
              ),
              child: Row(
                spacing: AppDesign.spaceXs,
                children: [
                  Expanded(
                    child: ConsoleFitText(
                      [_name],
                      textAlign: TextAlign.start,
                      style: _pageStyle(context),
                    ),
                  ),
                  const Icon(Icons.close, size: AppDesign.removeIconSize),
                ],
              ),
            ),
          },
        ),
      ),
    ),
  );
}

enum _PageKeyStyle {
  /// Only the icon. The readout beside it has the name.
  icon,

  /// The icon over the name, which has the whole width of the sidebar.
  tile,
  row,
}

class _PageTileFace extends StatelessWidget {
  final Widget icon;
  final String name;
  const _PageTileFace(this.icon, this.name);

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceXs),
    child: Column(
      children: [
        Expanded(child: Center(child: icon)),
        ConsoleFitText([name], style: _pageStyle(context)),
        const SizedBox(height: AppDesign.spaceXs),
      ],
    ),
  );
}

/// Shared geometry keeps the readout centred between the available controls.
class MixerBarFrame extends StatelessWidget {
  const MixerBarFrame({
    super.key,
    required this.compact,
    required this.onHome,
    required this.homeLabel,
    required this.readout,
    required this.actions,
    this.startsWithKey = false,
    this.endKey,
    this.signs,
    this.mark,
    this.homeStays = false,
    this.homeIcon,
  });
  final bool compact;

  /// Where what is in the readout begins, from the left of the bar.
  static double readoutLeft({required bool compact}) =>
      AppDesign.spaceMd -
      AppDesign.spaceSm +
      AppDesign.touchTarget +
      2 * AppDesign.spaceXs +
      (compact ? AppDesign.spaceXs : AppDesign.spaceSm) +
      AppDesign.spaceMd +
      1;

  /// What the whole page is about, beside the readout and never over it.
  final Widget? mark;

  /// A notice leaves [onHome] free too. It is the only way out of the page.
  final bool homeStays;

  /// Instead of the logo, where [onHome] leaves the page.
  final IconData? homeIcon;

  /// The readout begins with a key, which has its own space around the icon.
  final bool startsWithKey;

  /// Between the readout and [actions], each with its own gap. A notice leaves
  /// them free.
  final Widget? signs;

  /// At the right of the readout, in its frame.
  final Widget? endKey;
  final VoidCallback? onHome;
  final String homeLabel;
  final Widget readout;
  final List<Widget> actions;

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final gap = SizedBox(
      width: compact ? AppDesign.spaceXs : AppDesign.spaceSm,
    );
    final home = [
      _BrandButton(onHome: onHome, label: homeLabel, icon: homeIcon),
      gap,
    ];
    return ConsoleControlBar(
        verticalPadding: AppDesign.toolbarVerticalPadding,
        minHeight: compact
            ? AppDesign.toolbarCompactHeight
            : AppDesign.toolbarHeight,
        // The logo has space in its picture and around it.
        startAir: AppDesign.spaceSm,
        decoration: BoxDecoration(
          color: palette.background,
          border: Border(bottom: BorderSide(color: palette.line)),
        ),
        child: Row(
          children: [
            if (homeStays) ...home,
            // A notice leaves the keys free, as Tools leads to other pages.
            Expanded(
              child: ConsoleNoticeSlot(
                corners: AppDesign.radius,
                child: Row(
                  children: [
            if (!homeStays) ...home,
            Expanded(
              child: Container(
                padding: EdgeInsets.only(
                  left: startsWithKey ? 0 : AppDesign.spaceMd,
                  right: endKey == null && mark == null
                      ? AppDesign.spaceMd
                      : 0,
                ),
                height: AppDesign.touchTarget,
                decoration: BoxDecoration(
                  color: palette.panel,
                  borderRadius: AppDesign.radius,
                  border: Border.all(color: palette.line),
                ),
                child: endKey == null && mark == null
                    ? readout
                    : Row(
                        children: [
                          Expanded(child: readout),
                          ?mark,
                          // The frame takes a line of the height.
                          if (endKey case final key?) FittedBox(child: key),
                        ],
                      ),
              ),
            ),
                  ],
                ),
              ),
            ),
            ?signs,
            for (final action in actions) ...[gap, action],
          ],
        ),
    );
  }
}

/// In the place of the mixer name while a show is prepared: what is changed
/// here reaches no mixer.
class PreparedShowMark extends StatelessWidget {
  final bool compact;

  /// A row of its own in the sidebar.
  final bool wide;
  const PreparedShowMark({super.key, this.compact = false, this.wide = false});

  /// Wide enough for its two lines on a phone, also with larger text.
  static double _compactWidth(BuildContext context) =>
      AppDesign.spaceLg +
      AppDesign.touchTarget *
          (MediaQuery.textScalerOf(context).scale(1).clamp(1, 1.5));

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    void tell() => showConsoleNotice(
      context,
      const ConsoleNotice(
        'Saved here. Connect the mixer, then open Scenes, Prepared shows.',
      ),
    );
    return Semantics(
      container: true,
      button: true,
      label: 'Prepared show, no mixer connected',
      excludeSemantics: true,
      onTap: tell,
      child: Padding(
        padding: wide
            ? EdgeInsets.zero
            : const EdgeInsets.symmetric(horizontal: AppDesign.spaceXs),
        child: Material(
          type: MaterialType.transparency,
          child: InkWell(
            onTap: tell,
            borderRadius: AppDesign.radius,
            child: SizedBox(
              width: compact ? _compactWidth(context) : null,
              height: AppDesign.touchTarget,
              child: Center(
                widthFactor: compact || wide ? null : 1,
                child: Container(
                  width: wide ? double.infinity : null,
                  padding: const EdgeInsets.symmetric(
                    horizontal: AppDesign.spaceXs,
                    vertical: AppDesign.spaceXs / 2,
                  ),
                  decoration: BoxDecoration(
                    border: Border.all(color: palette.accent),
                    borderRadius: AppDesign.radius,
                  ),
                  // Two short lines on a phone, where the readout needs the
                  // width.
                  child: FittedBox(
                    fit: BoxFit.scaleDown,
                    child: Text(
                      compact ? 'Prepared\nshow' : 'Prepared show',
                      textAlign: TextAlign.center,
                      style: mixerType(
                        context,
                        AppDesign.caption,
                        weight: FontWeight.w600,
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

// Readiness listens directly to controls without enabling unverified values.
class _MixerConnectionStatus extends StatelessWidget {
  final MixerController controller;
  final bool compact;
  const _MixerConnectionStatus({
    required this.controller,
    required this.compact,
  });

  @override
  Widget build(BuildContext context) {
    final channels = controller.channels
        .where(
          (c) =>
              c.channel != null &&
              !controller.store.engine.locks.containsKey(c.channel) &&
              controller.store.accessTargetAllowed(c.key),
        )
        .take(8)
        .toList();
    final notes = [
      for (final channel in channels)
        controller.store.controlReadyNote(channel.channel!),
    ];
    return ListenableBuilder(
      listenable: Listenable.merge(notes),
      builder: (context, _) {
        // Do not wait for a mute this mix does not have, or for a fader this
        // client may not move.
        var ready = 0;
        for (var i = 0; i < notes.length; i++) {
          final ch = channels[i].channel!;
          final wanted =
              (controller.store.faderLockedReason(ch) == null ? 1 : 0) |
              (controller.store.muteOpen(ch) ? 2 : 0);
          if (notes[i].value & wanted == wanted) ready++;
        }
        final syncing =
            notes.isNotEmpty &&
            ready < notes.length &&
            !controller.store.mixPathInactive;
        return Text(
          syncing
              ? 'Syncing $ready/${notes.length}'
              : controller.connectionDisplayName,
          maxLines: 1,
          textAlign: TextAlign.right,
          style: mixerType(
            context,
            compact ? 11 : 13,
            color: syncing
                ? ConsolePalette.of(context).mutedText
                : ConsolePalette.of(context).text,
          ),
        );
      },
    );
  }
}

/// Target and control names stacked in the readout's left lane.
Widget _readoutLabels(
  BuildContext context,
  String target,
  String control,
  bool compact, {
  bool centered = false,
}) {
  final style = mixerType(
    context,
    compact ? 12 : 14,
    color: ConsolePalette.of(context).mutedText,
  );
  return Column(
    mainAxisAlignment: MainAxisAlignment.center,
    crossAxisAlignment: centered
        ? CrossAxisAlignment.center
        : CrossAxisAlignment.start,
    children: [
      ConsoleShrink(child: Text(target, maxLines: 1, overflow: TextOverflow.ellipsis, style: style)),
      ConsoleShrink(child: Text(control, maxLines: 1, overflow: TextOverflow.ellipsis, style: style)),
    ],
  );
}

/// A small line over a name, together in the middle of the bar.
Widget _readoutName(BuildContext context, String over, String name) => Column(
  mainAxisAlignment: MainAxisAlignment.center,
  crossAxisAlignment: CrossAxisAlignment.start,
  spacing: AppDesign.spaceXs / 2,
  children: [
    Flexible(
      child: ConsoleShrink(child: Text(
        over,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
        style: mixerType(
          context,
          AppDesign.minorText,
          color: ConsolePalette.of(context).mutedText,
        ).copyWith(height: 1),
      )),
    ),
    ConsoleFitText(
      [name],
      textAlign: TextAlign.start,
      style: mixerType(context, AppDesign.body, weight: FontWeight.w600),
    ),
  ],
);

/// Accent numeric value shown in the readout's centre lane.
TextStyle _valueStyle(BuildContext context, bool compact) => mixerType(
  context,
  compact ? AppDesign.compactParameterValue : AppDesign.parameterValue,
  color: ConsolePalette.of(context).accent,
  weight: FontWeight.w700,
).copyWith(fontFeatures: const [FontFeature.tabularFigures()]);

String _targetLabel(MixerChannel channel) =>
    channel.master && channel.name == 'Main' && channel.number == 'LR'
    ? 'Main LR'
    : channel.name;

String _controlLabel(MixerReadoutControl control, {String? sendMix}) =>
    switch (control) {
      MixerReadoutControl.volume =>
        sendMix == null ? 'Fader' : 'Send to $sendMix',
      MixerReadoutControl.pan => sendMix == null ? 'Pan' : 'Pan to $sendMix',
      MixerReadoutControl.gain => 'Gain',
    };

/// Only this readout follows focus changes and live fader/pan writes.
class _SelectedLevel extends StatefulWidget {
  final MixerController controller;
  final MixerChannel? channel;
  final MixerReadoutControl control;
  final bool compact;

  /// What the value belongs to, over it, and shorter forms of that.
  final List<String>? caption;

  /// The caption stands left of the value where there is room for both.
  final bool beside;

  /// The page the strips are on, in a place of its own over the name.
  final String? page;
  const _SelectedLevel({
    this.page,
    this.caption,
    this.beside = false,
    required this.controller,
    required this.channel,
    required this.control,
    required this.compact,
  });

  @override
  State<_SelectedLevel> createState() => _SelectedLevelState();
}

class _SelectedLevelState extends State<_SelectedLevel> {
  final _text = TextEditingController();
  final _focus = FocusNode();
  bool _editing = false;
  Object? _entryLayer;
  String? _editKey;
  Object? _gainContext;
  bool Function()? _entryCurrent;
  Listenable? _entryChanges;
  MixerReadoutControl? _editControl;
  String? _error;
  MixerController get controller => widget.controller;
  MixerChannel? get channel => widget.channel;
  MixerReadoutControl get control => widget.control;
  bool get compact => widget.compact;

  @override
  void didUpdateWidget(covariant _SelectedLevel oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != controller ||
        oldWidget.channel?.key != channel?.key ||
        oldWidget.control != control) {
      _endEntry();
    }
  }

  @override
  void dispose() {
    _entryChanges?.removeListener(_checkEntry);
    _text.dispose();
    _focus.dispose();
    super.dispose();
  }

  void _begin() {
    final ch = channel;
    if (ch == null || _editing || !_ready(ch)) return;
    final initial = switch (control) {
      MixerReadoutControl.volume => faderDb(
        controller.faderNoteOf(ch.channel, ch.master).value,
      ),
      MixerReadoutControl.pan =>
        controller.store
            .mixerPanScale(ch.channel!)
            ?.value(controller.panNoteOf(ch.channel!).value),
      MixerReadoutControl.gain => (ch.params['gain'] as num?)?.toDouble(),
    };
    if (initial == null) return;
    _entryLayer = (controller.stripLayer, controller.activeLayer);
    _editKey = ch.key;
    _gainContext = control == MixerReadoutControl.gain
        ? controller.gainContextOf(ch)
        : null;
    _entryCurrent = control == MixerReadoutControl.gain
        ? null
        : controller.store.captureMixerEntry(
            ch.master ? null : ch.channel,
            pan: control == MixerReadoutControl.pan,
          );
    _editControl = control;
    // Unmounting the field alone leaves its draft alive if the mix returns.
    // Observe just the selected control for the lifetime of this entry.
    _entryChanges = Listenable.merge([
      controller,
      controller.readoutFocus,
      if (control != MixerReadoutControl.gain)
        controller.store.controlReadyNote(ch.master ? -1 : ch.channel!),
      if (control == MixerReadoutControl.volume)
        controller.faderNoteOf(ch.channel, ch.master),
      if (control == MixerReadoutControl.pan) controller.panNoteOf(ch.channel!),
    ])..addListener(_checkEntry);
    _text.text = initial.isFinite ? initial.toStringAsFixed(1) : '-∞';
    _text.selection = TextSelection(
      baseOffset: 0,
      extentOffset: _text.text.length,
    );
    setState(() {
      _editing = true;
      _error = null;
    });
    _focus.requestFocus();
  }

  void _endEntry() {
    _entryChanges?.removeListener(_checkEntry);
    _entryChanges = null;
    _entryCurrent = null;
    _editing = false;
    _focus.unfocus();
  }

  void _cancel() {
    if (_editing) setState(_endEntry);
  }

  bool _ready(MixerChannel ch) {
    if (control == MixerReadoutControl.gain) {
      return controller.gainRangeOf(ch) != null;
    }
    final ready = controller.store
        .controlReadyNote(ch.master ? -1 : ch.channel!)
        .value;
    return control == MixerReadoutControl.volume
        ? ready & 1 != 0
        : ready & 4 != 0;
  }

  bool _current(MixerChannel ch) =>
      ch.key == _editKey &&
      control == _editControl &&
      controller.readoutChannel?.key == _editKey &&
      controller.readoutFocus.value.control == control &&
      (controller.stripLayer, controller.activeLayer) == _entryLayer &&
      _ready(ch) &&
      (control == MixerReadoutControl.gain
          ? controller.gainContextOf(ch) == _gainContext
          : _entryCurrent?.call() == true);

  void _checkEntry() {
    final ch = channel;
    if (_editing && (ch == null || !_current(ch))) _cancel();
  }

  void _submit() {
    final ch = channel;
    if (!_editing || ch == null || !_current(ch)) {
      _cancel();
      return;
    }
    final raw = _text.text
        .trim()
        .toLowerCase()
        .replaceAll(',', '.')
        .replaceAll('−', '-');
    final volume = control == MixerReadoutControl.volume;
    final silence = volume && const {'-inf', '-infinity', '-∞'}.contains(raw);
    final parsed = double.tryParse(raw);
    if (!silence && (parsed == null || !parsed.isFinite)) {
      setState(() => _error = 'Enter a number');
      return;
    }
    final range = switch (control) {
      MixerReadoutControl.volume => controller.store.mixerEntryRange(
        ch.channel,
      ),
      MixerReadoutControl.gain => controller.gainRangeOf(ch),
      MixerReadoutControl.pan =>
        controller.store.mixerPanScale(ch.channel!)?.range,
    };
    if (range == null) {
      _cancel();
      return;
    }
    final value = silence ? double.negativeInfinity : parsed!;
    // Check the full entry before rounding so an out-of-range value never
    // becomes a valid command at the limit.
    final low = value < range.first;
    if (!silence && (low || value > range.last)) {
      final boundary = low ? range.first : range.last;
      final limit = (volume ? boundary.toStringAsFixed(1) : boundary.toString())
          .replaceFirst(RegExp(r'\.0$'), '');
      final unit = compact || control == MixerReadoutControl.pan ? '' : ' dB';
      setState(() => _error = '${low ? 'Min' : 'Max'} $limit$unit');
      return;
    }
    final rounded = value.isFinite ? (value * 10).roundToDouble() / 10 : value;
    final level = rounded < range.first || rounded > range.last
        ? value
        : rounded;
    switch (control) {
      case MixerReadoutControl.volume:
        _cancel();
        controller.setLevelDb(ch, level);
      case MixerReadoutControl.pan:
        final scale = controller.store.mixerPanScale(ch.channel!);
        if (scale == null) {
          _cancel();
          return;
        }
        _cancel();
        controller.setPan(ch, scale.position(value));
      case MixerReadoutControl.gain:
        final step = controller.gainStepOf(ch);
        if (step != null && step.resolve(value) == null) {
          setState(() => _error = 'Use ${step.size} dB steps');
          return;
        }
        _cancel();
        controller.setGain(
          ch,
          step == null ? level : value,
          expected: _gainContext,
        );
    }
  }

  @override
  Widget build(BuildContext context) {
    final ch = channel;
    if (ch == null) return _value(context, '-');
    if (control == MixerReadoutControl.volume &&
        controller.store.mixerEntryRange(ch.channel) == null) {
      return _value(context, '-', enabled: false);
    }
    if (control == MixerReadoutControl.gain) {
      if (controller.gainRangeOf(ch) == null) {
        return _value(context, '-', enabled: false);
      }
      final gain = (ch.params['gain'] as num?)?.toDouble();
      if (gain == null) return _value(context, '-', enabled: false);
      return ValueListenableBuilder(
        valueListenable: controller.gainInHand,
        builder: (context, held, _) => _value(
          context,
          held?.key == ch.key ? held!.text : '${gain.toStringAsFixed(1)} dB',
        ),
      );
    }
    if (ch.master && control == MixerReadoutControl.volume) {
      return ValueListenableBuilder<int>(
        valueListenable: controller.store.controlReadyNote(-1),
        builder: (context, ready, _) => ready & 17 == 0
            ? _value(context, '-', enabled: false)
            : _liveValue(context, ch),
      );
    }
    if (control == MixerReadoutControl.pan) {
      if (ch.channel == null || ch.master) {
        return _value(context, '-', enabled: false);
      }
      return ValueListenableBuilder<int>(
        valueListenable: controller.store.controlReadyNote(ch.channel!),
        builder: (context, ready, _) => ready & 4 == 0
            ? _value(context, '-', enabled: false)
            : _liveValue(context, ch),
      );
    }
    return _liveValue(context, ch);
  }

  Widget _liveValue(BuildContext context, MixerChannel ch) =>
      ValueListenableBuilder<double>(
        valueListenable: control == MixerReadoutControl.pan
            ? controller.panNoteOf(ch.channel!)
            : controller.faderNoteOf(ch.channel, ch.master),
        builder: (context, value, _) => _value(
          context,
          control == MixerReadoutControl.pan
              ? panText(value)
              : '${fmtDb(value)} dB',
          enabled: control == MixerReadoutControl.pan || value.isFinite,
        ),
      );

  Widget _value(BuildContext context, String text, {bool enabled = true}) {
    final ch = channel;
    final onEdit = ch == null || !enabled ? null : _begin;
    if (_editing && onEdit != null) {
      return ConstrainedBox(
        constraints: const BoxConstraints(
          minWidth: AppDesign.touchTarget,
          minHeight: AppDesign.touchTarget,
        ),
        child: CallbackShortcuts(bindings: {const SingleActivator(LogicalKeyboardKey.escape): _cancel}, child: TextField(
          controller: _text,
          focusNode: _focus,
          autofocus: true,
          textAlign: TextAlign.center,
          keyboardType: const TextInputType.numberWithOptions(
            signed: true,
            decimal: true,
          ),
          textInputAction: TextInputAction.done,
          style: _valueStyle(context, compact),
          decoration: InputDecoration(
            isDense: true,
            contentPadding: EdgeInsets.symmetric(
              vertical: _error == null ? AppDesign.spaceSm : 0,
              horizontal: AppDesign.spaceXs,
            ),
            errorStyle: AppDesign.text(size: AppDesign.caption, height: 1),
            hintText: text,
            errorText: _error,
          ),
          onChanged: (_) {
            if (_error != null) setState(() => _error = null);
          },
          onSubmitted: (_) => _submit(),
          onTapOutside: (_) => _cancel(),
        ),),
      );
    }
    final style = _valueStyle(context, compact);
    return Semantics(
      button: onEdit != null,
      excludeSemantics: true,
      label: ch == null
          ? controller.connected
                ? 'No channel selected'
                : 'Connecting'
          : '${_targetLabel(ch)} ${_controlLabel(control, sendMix: ch.master ? null : controller.sendsOnFadersBusName)}, $text',
      hint: onEdit == null ? null : 'Activate to type a value',
      onTap: onEdit,
      child: ConsoleFocus(onTap: onEdit, child: GestureDetector(
        onTap: onEdit,
        behavior: HitTestBehavior.opaque,
        child: ConstrainedBox(
          constraints: const BoxConstraints(
            minWidth: AppDesign.touchTarget,
            minHeight: AppDesign.touchTarget,
          ),
          child: widget.beside
              ? LayoutBuilder(
                  builder: (context, room) => _lanes(
                    context,
                    text,
                    style,
                    beside: room.maxWidth >= AppDesign.touchTarget * 3,
                  ),
                )
              : _lanes(context, text, style, beside: false),
        ),
      ),),
    );
  }

  /// The caption and the value, each in a place that neither of them moves.
  Widget _lanes(
    BuildContext context,
    String text,
    TextStyle style, {
    required bool beside,
  }) {
    final p = ConsolePalette.of(context);
    // Without the space under the letters, which would set them too low.
    if (beside) style = style.copyWith(height: 1);
    // Sized for the longest value, so it does not change with it.
    final value = FittedBox(
      fit: BoxFit.scaleDown,
      child: Stack(
        alignment: beside ? Alignment.centerRight : Alignment.center,
        children: [
          Visibility(
            visible: false,
            maintainState: true,
            maintainAnimation: true,
            maintainSize: true,
            child: Text('-88.8 dB', style: style),
          ),
          Text(text, maxLines: 1, style: style),
        ],
      ),
    );
    final caption = widget.caption;
    if (beside) {
      final channel = widget.channel;
      // Always two lines, so the name keeps its place when another control is
      // in use.
      final over = [
        // First, so that a long page name does not cut it off.
        if (controller.gainOnFaders) 'Gain',
        ?widget.page,
        if (control != MixerReadoutControl.gain || !controller.gainOnFaders)
          if (widget.page == null || control != MixerReadoutControl.volume)
            _controlLabel(control),
      ].join(' · ');
      return Row(
        children: [
          Expanded(
            child: channel == null
                ? ConsoleFitText(
                    [widget.page ?? ''],
                    textAlign: TextAlign.start,
                    style: mixerType(
                      context,
                      AppDesign.body,
                      weight: FontWeight.w600,
                    ),
                  )
                : _readoutName(context, over, _targetLabel(channel)),
          ),
          if (channel != null) ...[
            const SizedBox(width: AppDesign.spaceSm),
            value,
          ],
        ],
      );
    }
    return Center(
      widthFactor: 1,
      heightFactor: 1,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          if (caption != null)
            ConsoleFitText(
              caption,
              leastSize: AppDesign.microText,
              style: mixerType(context, AppDesign.caption, color: p.mutedText),
            ),
          value,
        ],
      ),
    );
  }
}

TextStyle _pageStyle(BuildContext context) =>
    mixerType(context, AppDesign.caption, weight: FontWeight.w600);

/// Opens another page. Over the strips it is only an icon, and the readout
/// beside it names the open page.
class _PageButton extends StatelessWidget {
  final MixerController controller;
  final bool named;
  const _PageButton(this.controller, {this.named = false});

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final page = controller.activeLayer;
    final full = controller.onFullPage;
    void open() => showMixerPages(context, controller);
    final icon = Icon(
      full ? Icons.layers_outlined : Icons.layers,
      size: named ? AppDesign.removeIconSize : AppDesign.iconSize,
      color: full
          ? p.mutedText
          : p.readable(mixerPageColor(p, page) ?? p.accent),
    );
    return Semantics(
      button: true,
      excludeSemantics: true,
      label: 'Page ${page.name}, opens another page',
      onTap: open,
      child: InkWell(
        borderRadius: AppDesign.actionCorners,
        onTap: open,
        child: HoldToEdit(
          controller: controller,
          onEdit: () => controller.edit.beginAtPage(controller.selectionKey),
          child: SizedBox(
            height: AppDesign.touchTarget,
            child: named ? _PageTileFace(icon, page.name) : Center(child: icon),
          ),
        ),
      ),
    );
  }
}

/// Persistent logo navigation using the shell-provided destination.
class _BrandButton extends StatelessWidget {
  final VoidCallback? onHome;
  final String label;

  /// In the place of the logo, where the key leaves the page.
  final IconData? icon;
  const _BrandButton({required this.onHome, required this.label, this.icon});
  @override
  Widget build(BuildContext context) {
    if (icon case final icon?) {
      return Padding(
        padding: const EdgeInsets.symmetric(
          horizontal: AppDesign.spaceXs,
          vertical: AppDesign.spaceXs / 2,
        ),
        child: ConsoleIconButton(
          label: label,
          filled: true,
          onPressed: onHome,
          child: Icon(
            icon,
            size: AppDesign.iconSize,
            color: ConsolePalette.of(context).text,
          ),
        ),
      );
    }
    const logo = BrandLogo(size: AppDesign.touchTarget);
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        Semantics(
          excludeSemantics: true,
          enabled: onHome != null,
          button: true,
          label: 'OpenFader - $label',
          onTap: onHome,
          child: InkWell(
            borderRadius: BorderRadius.circular(10),
            onTap: onHome,
            child: Padding(
              padding: const EdgeInsets.symmetric(
                horizontal: AppDesign.spaceXs,
                vertical: AppDesign.spaceXs / 2,
              ),
              child: logo,
            ),
          ),
        ),
      ],
    );
  }
}

/// Selected controls use the same centered readout lanes on every mixer.
class SelectedControlReadout extends StatelessWidget {
  final SelectedControlReadoutData data;
  final bool compact;
  final String connectionName;
  final VoidCallback? onConnection;

  /// The value under its name, for the sidebar.
  final bool stacked;

  const SelectedControlReadout({
    super.key,
    this.stacked = false,
    required this.data,
    required this.compact,
    this.connectionName = '',
    this.onConnection,
  });

  @override
  Widget build(BuildContext context) => Flex(
    direction: stacked ? Axis.vertical : Axis.horizontal,
    crossAxisAlignment: stacked
        ? CrossAxisAlignment.stretch
        : CrossAxisAlignment.center,
    children: [
      // The value tells the same names.
      Expanded(
        child: ExcludeSemantics(child: compact && !stacked
            ? _readoutName(context, data.target, data.label)
            : _readoutLabels(
                context,
                data.target,
                data.label,
                compact,
                centered: stacked,
              )),
      ),
      Expanded(
        child: Semantics(
          button: data.onEdit != null,
          excludeSemantics: true,
          onTap: data.onEdit,
          label:
              '${data.target}, ${data.label}, ${data.value}'
              '${data.unconfirmed ? ', unconfirmed' : ''}',
          hint: data.onEdit == null ? null : 'Activate to type a value',
          child: InkWell(
            onTap: data.onEdit,
            child: Align(
              alignment: compact && !stacked
                  ? Alignment.centerRight
                  : Alignment.center,
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: compact && !stacked
                    ? CrossAxisAlignment.end
                    : CrossAxisAlignment.center,
                children: [
                  FittedBox(
                    fit: BoxFit.scaleDown,
                    child: Text(
                      data.value,
                      style: _valueStyle(
                        context,
                        compact,
                      ).copyWith(height: 1),
                    ),
                  ),
                  if (data.unconfirmed)
                    Text(
                      '(unconfirmed)',
                      style: mixerType(
                        context,
                        11,
                        color: ConsolePalette.of(context).mutedText,
                      ),
                    ),
                ],
              ),
            ),
          ),
        ),
      ),
      if (!compact && !stacked)
        Expanded(
          child: connectionName.isEmpty
              ? const SizedBox.shrink()
              : InkWell(
                  onTap: onConnection,
                  child: Align(
                    alignment: Alignment.centerRight,
                    child: FittedBox(
                      fit: BoxFit.scaleDown,
                      child: Text(
                        connectionName,
                        maxLines: 1,
                        style: mixerType(
                          context,
                          13,
                          color: ConsolePalette.of(context).text,
                        ),
                      ),
                    ),
                  ),
                ),
        ),
    ],
  );
}
