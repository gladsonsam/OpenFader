import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../../ui/console.dart';
import '../../widgets/channel_symbol.dart';
import '../controller.dart';
import '../surface_layout.dart';
import 'banks.dart' show mixerSoloAction, showMixTools;
import 'hold_to_edit.dart';
import 'layout_setup_menu.dart';
import 'talkback_key.dart';

/// Something that goes on in the background, such as a recording.
typedef BarActivity = ({
  String label,
  IconData icon,
  Color color,
  VoidCallback onOpen,
});

/// What the keys of the toolbar and the sidebar do.
class BarActions {
  final ValueChanged<MixerDestination> onNavigate;

  /// Back to the mixer from [pageTitle], which is null on the mixer itself.
  final VoidCallback? onHome;
  final String? pageTitle;
  final VoidCallback? onOpenTools, onSnapshotSteps, onRecorder, onEditLayout;

  /// Opens the layout editor at a key.
  final ValueChanged<BarItem>? onEditKey;
  final BarActivity? activity;

  /// What waits for somebody, or that this device can only look on.
  final BarActivity? access;

  /// Null when the mixer has no talkback to switch.
  final Talkback? talkback;

  /// Why a key does nothing here. It keeps its place and says so.
  final Map<BarItem, String> unavailable;

  /// Keys that this mixer or this window does not have. They are not shown; the
  /// layout keeps them for others.
  final Set<BarItem> absent;

  /// Whether the settings of several chosen channels can be opened from here.
  final bool sharedSettings;
  const BarActions({
    required this.onNavigate,
    this.onHome,
    this.pageTitle,
    this.onOpenTools,
    this.onSnapshotSteps,
    this.onRecorder,
    this.onEditLayout,
    this.onEditKey,
    this.activity,
    this.access,
    this.talkback,
    this.unavailable = const {},
    this.absent = const {},
    this.sharedSettings = true,
  });

  List<BarItem> shown(List<BarItem> items) => absent.isEmpty
      ? items
      : [
          for (final item in items)
            if (!absent.contains(item)) item,
        ];
}

List<List<T>> pairs<T>(List<T> items) => [
  for (var i = 0; i < items.length; i += 2) items.skip(i).take(2).toList(),
];

abstract final class BarMetrics {
  static bool hasSidebar(Size size) =>
      size.width >= AppDesign.narrowBreakpoint &&
      !AppDesign.landscapePhone(size);

  /// The rows beside the keys on a phone on its side: the page, the readout
  /// and one to spare.
  static const _rowsOnSide = 3;

  /// The keys that are on the screen, in the toolbar or the sidebar.
  static List<BarItem> keys(
    SurfaceLayout surface,
    BarActions actions,
    Size size,
  ) {
    final rail = hasSidebar(size);
    return [
      ...BarItem.fit(actions.shown(surface.bar(rail: rail)), room(size)),
      if (rail) ...actions.shown(surface.sidebar),
    ];
  }

  /// How many keys the toolbar has room for beside a readable readout.
  static int room(Size size, {double below = 0}) {
    if (AppDesign.landscapePhone(size)) {
      final rows =
          ((size.height - below) / (AppDesign.touchTarget + AppDesign.spaceXs))
              .floor() -
          (below == 0 ? _rowsOnSide : _rowsOnSide - 1);
      // Two in a row, and the first place goes to the way back.
      return (rows * 2 - 1).clamp(below == 0 ? 3 : 1, BarItem.values.length);
    }
    final compact = size.width < AppDesign.compactToolbarBreakpoint;
    final gap = compact ? AppDesign.spaceXs : AppDesign.spaceSm;
    const key = AppDesign.touchTarget;
    final readout = key * (compact ? 3 : 7);
    final free = size.width - 2 * AppDesign.spaceSm - key - gap - readout;
    return (free / (key + gap)).floor().clamp(1, BarItem.values.length);
  }
}

/// The picture on a key of [item].
class BarItemIcon extends StatelessWidget {
  final BarItem item;
  final Color? color;

  /// While it is switched on.
  final bool on;
  const BarItemIcon(this.item, {super.key, this.color, this.on = false});

  @override
  Widget build(BuildContext context) => draw(context, item, color, on);

  static Widget draw(
    BuildContext context,
    BarItem item,
    Color? color,
    bool on,
  ) => switch (item) {
    BarItem.effects => const EffectsIcon(),
    _ => Icon(
      switch (item) {
        BarItem.solo => Icons.headset_off,
        BarItem.effects || BarItem.tools => Icons.apps,
        BarItem.settings => Icons.settings_outlined,
        BarItem.meters => Icons.bar_chart,
        BarItem.monitor => Icons.headphones,
        BarItem.scenes => Icons.bookmarks_outlined,
        BarItem.routing => Icons.alt_route,
        BarItem.recorder => Icons.fiber_manual_record,
        BarItem.talkback =>
          on ? Icons.record_voice_over : Icons.record_voice_over_outlined,
        BarItem.mixTools => Icons.handyman_outlined,
        BarItem.names => Icons.label_outline,
        BarItem.channels => Icons.checklist,
        BarItem.setups => Icons.switch_account_outlined,
        BarItem.connections => Icons.router_outlined,
        BarItem.layout => Icons.dashboard_customize_outlined,
      },
      size: AppDesign.iconSize,
      color: color ?? ConsolePalette.of(context).mutedText,
    ),
  };
}

/// One key of the toolbar or the sidebar. The key of the open page closes it.
class BarKey extends StatelessWidget {
  final BarItem item;
  final MixerController controller;
  final BarActions actions;

  /// Marks what goes on in the background on the Tools key: an activity at its
  /// end, access at its start.
  final bool badge;

  /// With its name, over the full width it is given.
  final bool wide;

  /// Among the tiles of Tools.
  final bool tile;
  const BarKey(
    this.item, {
    super.key,
    required this.controller,
    required this.actions,
    this.badge = false,
    this.wide = false,
    this.tile = false,
  });

  /// The name of the page it opens.
  String get _page => switch (item) {
    BarItem.effects => 'FX',
    BarItem.connections => 'Connection',
    _ => item.label,
  };

  @override
  Widget build(BuildContext context) {
    final talkback = actions.talkback;
    if (item != BarItem.talkback ||
        talkback == null ||
        actions.unavailable[item] != null) {
      final edit = actions.onEditKey;
      // Holding these already does something, or could end what is heard.
      if (edit == null ||
          item == BarItem.solo ||
          item == BarItem.talkback ||
          item == BarItem.tools && !tile && actions.onSnapshotSteps != null) {
        return _key(context);
      }
      return HoldToEdit(
        controller: controller,
        onEdit: () => edit(item),
        child: _key(context),
      );
    }
    return TalkbackKey(
      talkback: talkback,
      builder: (context, on) => _key(context, live: on),
    );
  }

  /// [live] while the talkback behind the key is on.
  Widget _key(BuildContext context, {bool? live}) {
    final p = ConsolePalette.of(context);
    final on = live ?? false;
    final solo = item == BarItem.solo;
    final soloed = solo && controller.hasSolo;
    final open = actions.pageTitle == _page;
    final reason = solo && !soloed
        ? 'No channel is soloed'
        : open
        ? null
        : actions.unavailable[item];
    VoidCallback go(MixerDestination to) =>
        () => actions.onNavigate(to);
    final action = open
        ? actions.onHome
        : live != null
        ? () {}
        : switch (item) {
            BarItem.solo =>
              controller.store.canClearSolos
                  ? () => mixerSoloAction(context, controller)
                  : null,
            BarItem.effects => go(MixerDestination.fx),
            BarItem.settings => go(MixerDestination.settings),
            BarItem.tools => actions.onOpenTools,
            BarItem.meters => go(MixerDestination.meters),
            BarItem.monitor => go(MixerDestination.monitor),
            BarItem.scenes => go(MixerDestination.scenes),
            BarItem.routing => go(MixerDestination.routing),
            BarItem.recorder => actions.onRecorder,
            BarItem.talkback => null,
            BarItem.mixTools => () => unawaited(
              showMixTools(context, controller),
            ),
            BarItem.names => go(MixerDestination.names),
            BarItem.channels => () {
              actions.onHome?.call();
              controller.choice.start();
            },
            BarItem.setups => () => unawaited(
              showLayoutSetups(context, controller),
            ),
            BarItem.connections => go(MixerDestination.connect),
            BarItem.layout => actions.onEditLayout,
          };
    final name = solo && controller.store.exclusiveSoloEnabled
        ? 'Release solo'
        : item.label;
    final marked = badge && item == BarItem.tools;
    final activity = marked ? actions.activity : null;
    final access = marked ? actions.access : null;
    // Where it can be cleared, the toolbar has a key for it.
    final hiddenSolo =
        marked && controller.hasSolo && actions.absent.contains(BarItem.solo);
    final label = [
      name,
      if (hiddenSolo) 'a channel is soloed',
      ?activity?.label,
      ?access?.label,
    ].join(', ');
    return ConsoleReason(
      // Nothing to clear is no question; what a mixer lacks is.
      reason: solo ? null : reason,
      builder: (context, say) {
        final tap = reason == null ? action : say;
        if (tile) {
          return ConsoleTile(
            label: name,
            reason: reason,
            icon: BarItemIcon(item, on: on, color: on ? p.accent : null),
            onTap: tap,
          );
        }
        if (wide) {
          return ConsoleKey(
            label: name,
            icon: null,
            onPressed: tap,
            unavailableReason: reason,
            on: soloed || open || on,
            // The open page is no more than a place.
            outlined: open && !soloed && !on,
            tone: solo ? ConsoleKeyTone.solo : ConsoleKeyTone.accent,
            foreground: reason != null && !solo ? p.mutedText : null,
            size: ConsoleDensity.of(context).largeTargets
                ? ConsoleKeySize.regular
                : ConsoleKeySize.compact,
            expand: true,
            horizontalPadding: AppDesign.spaceXs,
          );
        }
        Widget icon = BarItemIcon.draw(
          context,
          item,
          soloed
              ? p.soloInk
              : on
              ? p.accent
              : null,
          on,
        );
        // The key itself dims when it cannot be tapped at all.
        if (reason != null && tap != null) icon = ConsoleDimmed(child: icon);
        if (access != null) {
          icon = Badge(
            backgroundColor: access.color,
            smallSize: AppDesign.spaceSm,
            alignment: AlignmentDirectional.topStart,
            child: icon,
          );
        }
        final key = ConsoleIconButton(
          label: reason == null ? label : '$label. $reason',
          selected: open || on,
          filled: true,
          onPressed: tap,
          child: activity == null && !hiddenSolo
              ? icon
              : Badge(
                  backgroundColor: hiddenSolo ? p.soloMark : activity!.color,
                  smallSize: AppDesign.spaceSm,
                  child: icon,
                ),
        );
        final steps = item == BarItem.tools ? actions.onSnapshotSteps : null;
        if (steps == null) return key;
        return MergeSemantics(
          child: Semantics(
            onLongPressHint: 'Step snapshots',
            onLongPress: steps,
            child: GestureDetector(
              excludeFromSemantics: true,
              onLongPress: steps,
              child: key,
            ),
          ),
        );
      },
    );
  }
}

class MixerSettingsButton extends StatelessWidget {
  const MixerSettingsButton({
    super.key,
    required this.onPressed,
    this.active = false,
  });
  final VoidCallback onPressed;
  final bool active;

  @override
  Widget build(BuildContext context) => ConsoleIconButton(
    label: 'Settings',
    selected: active,
    filled: true,
    onPressed: onPressed,
    child: Icon(
      Icons.settings_outlined,
      size: AppDesign.iconSize,
      color: ConsolePalette.of(context).mutedText,
    ),
  );
}
