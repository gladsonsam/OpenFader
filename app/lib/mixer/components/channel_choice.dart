import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../../core/haptics.dart';
import '../../ui/console.dart';
import '../../widgets/channel_name_editor.dart' show ChannelColorChip;
import '../controller.dart';
import '../page_layout.dart' show PieceKind;
import 'layout_pictures.dart' show PiecePicture;

/// A strip while channels are chosen: a tap anywhere on it chooses it, and
/// nothing on it can be moved by mistake.
class ChoiceOverlay extends StatelessWidget {
  final MixerController controller;
  final MixerChannel channel;
  final Widget child;
  const ChoiceOverlay({
    super.key,
    required this.controller,
    required this.channel,
    required this.child,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final choice = controller.choice;
    if (!choice.canChoose(channel)) {
      return ExcludeFocus(
        // It has no circle, and still tells which channel it is.
        child: IgnorePointer(
          child: Opacity(opacity: p.isLight ? .5 : .25, child: child),
        ),
      );
    }
    return ListenableBuilder(
      listenable: choice,
      child: ExcludeFocus(child: IgnorePointer(child: child)),
      builder: (context, child) {
        final on = choice.has(channel.key);
        void tap() {
          hapticTick();
          choice.toggle(channel);
        }

        return Semantics(
          button: true,
          selected: on,
          excludeSemantics: true,
          label: 'Choose ${channel.name}',
          onTap: tap,
          child: ConsoleFocus(
            onTap: tap,
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onTap: tap,
              child: Stack(
                fit: StackFit.expand,
                children: [
                  Opacity(opacity: on ? 1 : p.dimmed(.5), child: child),
                  ChoiceMark(on: on),
                ],
              ),
            ),
          ),
        );
      },
    );
  }
}

/// Over a strip that can be chosen: whether it is.
class ChoiceMark extends StatelessWidget {
  final bool on;
  const ChoiceMark({super.key, required this.on});

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return Stack(
      fit: StackFit.expand,
      children: [
        Container(
          margin: const EdgeInsets.only(right: 1),
          decoration: BoxDecoration(
            border: on ? Border.all(color: p.accent, width: 3) : null,
          ),
        ),
        // In the same place on every strip, over the fader.
        Center(
          child: Container(
            width: AppDesign.space2xl,
            height: AppDesign.space2xl,
            decoration: BoxDecoration(
              shape: BoxShape.circle,
              color: on ? p.accentFill : p.panel,
              border: Border.all(color: on ? p.accent : p.mutedText, width: 2),
            ),
            child: on
                ? Icon(Icons.check, size: AppDesign.iconSize, color: p.onAccent)
                : null,
          ),
        ),
      ],
    );
  }
}

/// Over a strip in an edit whose parts can be changed alone. A tap anywhere
/// chooses it.
class StripPickOverlay extends StatelessWidget {
  final MixerController controller;
  final MixerChannel channel;
  const StripPickOverlay({
    super.key,
    required this.controller,
    required this.channel,
  });

  @override
  Widget build(BuildContext context) {
    // The main strip is a type of its own.
    if (channel.master) return const SizedBox.expand();
    final on = controller.edit.picked.contains(channel.key);
    void tap() {
      hapticTick();
      controller.edit.togglePicked(channel.key);
    }

    return Semantics(
      button: true,
      selected: on,
      excludeSemantics: true,
      label: 'Choose ${channel.name}',
      onTap: tap,
      child: ConsoleFocus(
        onTap: tap,
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: tap,
          child: ChoiceMark(on: on),
        ),
      ),
    );
  }
}

/// Takes the place of the toolbar while channels are chosen, so no strip
/// moves.
class ChoiceBar extends StatelessWidget {
  final MixerController controller;
  final bool compact, side;

  /// Null where the page of a channel does not open.
  final VoidCallback? onSettings;
  const ChoiceBar({
    super.key,
    required this.controller,
    required this.onSettings,
    required this.compact,
    this.side = false,
  });

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge([controller, controller.choice]),
    builder: (context, _) => _bar(context),
  );

  Widget _bar(BuildContext context) {
    final p = ConsolePalette.of(context);
    final choice = controller.choice;
    final count = choice.count, progress = choice.progress;
    final none = count == 0 ? 'Choose channels first' : null;
    final busy = progress != null;
    Widget key(
      String label,
      IconData icon,
      void Function(BuildContext anchor) onTap, {
      String? reason,
      String? short,
      bool on = false,
      ConsoleKeyTone tone = ConsoleKeyTone.accent,
    }) => Expanded(
      child: Builder(
        builder: (anchor) {
          return _PictureKey(
            label: label,
            short: short,
            picture: Icon(icon, size: AppDesign.iconSize),
            on: on,
            tone: tone,
            reason: reason,
            dim: reason != null || busy,
            onPressed: busy
                ? null
                : reason == null
                ? () => onTap(anchor)
                : () => showConsoleNotice(
                    context,
                    ConsoleNotice(reason, icon: Icons.block, problem: true),
                  ),
          );
        },
      ),
    );

    final chosen = [
      Expanded(
        child: Semantics(
          liveRegion: true,
          child: Builder(
            builder: (anchor) => _PictureKey(
              label: busy ? 'Changing' : 'Chosen',
              short: busy ? 'Busy' : null,
              spoken: busy
                  ? 'Changing ${progress.done + 1} of ${progress.all}'
                  : '$count chosen',
              picture: ConsoleText(
                busy ? '${progress.done + 1}/${progress.all}' : '$count',
                role: ConsoleTextRole.sectionTitle,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
              onPressed: busy ? null : () => unawaited(_pick(anchor)),
            ),
          ),
        ),
      ),
    ];
    if (choice.asked) {
      final all = choice.allAsked;
      return _keys(p, [
        ...chosen,
        key(
          all ? 'None' : 'All',
          all ? Icons.deselect : Icons.select_all,
          (_) => choice.chooseAsked(!all),
        ),
        key('Cancel', Icons.close, (_) => choice.stop()),
        key(
          'Done',
          Icons.check,
          (_) => choice.giveAnswer(),
          reason: count == 0 ? 'Choose channels first' : null,
        ),
      ]);
    }

    final colors = choice.colors, groups = choice.groups;
    final muted = choice.allMuted;
    // What the chosen channels do not have leaves its place empty, so no other
    // key moves.
    Widget has(bool offered, Widget key) =>
        offered || count == 0 ? key : const Expanded(child: SizedBox.shrink());
    final keys = [
      ...chosen,
      has(
        colors.isNotEmpty,
        key(
          'Color',
          Icons.palette_outlined,
          (anchor) => showAnchoredPopover<void>(
            label: 'Color',
            anchor,
            (_) => _ColorPicker(controller, onDone: (e) => _say(context, e)),
          ),
          reason: none,
        ),
      ),
      has(
        groups.isNotEmpty || choice.newGroup != null,
        key(
          'Groups',
          Icons.groups_outlined,
          (anchor) => showAnchoredPopover<void>(
            label: 'Groups',
            anchor,
            (_) => _GroupPicker(controller, onDone: (e) => _say(context, e)),
          ),
          reason: none,
        ),
      ),
      key(
        'Fader',
        Icons.height,
        (anchor) => showAnchoredPopover<void>(
          anchor,
          (_) => _LevelSteps(controller, onDone: (e) => _say(context, e)),
        ),
        reason: none ?? (choice.hasLevels ? null : 'All of them are down'),
      ),
      has(
        choice.muteReason == null,
        key(
          muted ? 'Unmute' : 'Mute',
          Icons.volume_off_outlined,
          (_) => _say(context, choice.setMuted(!muted)),
          on: muted,
          tone: ConsoleKeyTone.mute,
          reason: none,
        ),
      ),
      if (onSettings case final open?)
        has(
          choice.settingsChannels.isNotEmpty,
          key(
            'Settings',
            short: 'Edit',
            Icons.tune,
            (_) => open(),
            reason: none,
          ),
        ),
      key('Undo', Icons.undo, (_) async {
        final error = await choice.undo();
        if (context.mounted) _say(context, error);
      }, reason: choice.undoReason),
      key('Done', Icons.check, (_) => choice.stop()),
    ];
    return _keys(p, keys);
  }

  /// A notice lies over all but the last two keys, which end the choice.
  Widget _keys(ConsolePalette p, List<Widget> keys) {
    if (side) {
      final rows = [
        for (var i = 0; i < keys.length; i += 2)
          Row(
            spacing: AppDesign.spaceXs,
            children: keys.skip(i).take(2).toList(),
          ),
      ];
      return Container(
        color: p.panel,
        // Four rows of keys fill the height of the toolbar below.
        padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceXs),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          mainAxisAlignment: MainAxisAlignment.center,
          spacing: AppDesign.spaceXs,
          children: [
            ConsoleNoticeSlot(
              child: Column(
                mainAxisSize: MainAxisSize.min,
                spacing: AppDesign.spaceXs,
                children: rows.sublist(0, rows.length - 1),
              ),
            ),
            rows.last,
          ],
        ),
      );
    }
    return ConsoleControlBar(
      verticalPadding: AppDesign.toolbarVerticalPadding,
      minHeight: compact
          ? AppDesign.toolbarCompactHeight
          : AppDesign.toolbarHeight,
      decoration: BoxDecoration(
        color: p.panel,
        border: Border(bottom: BorderSide(color: p.accent)),
      ),
      child: Stack(
        children: [
          Row(spacing: AppDesign.spaceXs, children: keys),
          Positioned.fill(
            child: FractionallySizedBox(
              alignment: Alignment.centerLeft,
              widthFactor: (keys.length - 2) / keys.length,
              child: const ConsoleNoticeSlot(child: SizedBox.expand()),
            ),
          ),
        ],
      ),
    );
  }

  void _say(BuildContext context, String? problem) {
    if (problem == null || !context.mounted) return;
    showConsoleNotice(
      context,
      ConsoleNotice(problem, icon: Icons.block, problem: true),
    );
  }

  Future<void> _pick(BuildContext anchor) async {
    final choice = controller.choice;
    final action = await showAnchoredMenu<VoidCallback>(anchor, [
      PopupMenuItem(
        value: () => choice.chooseHere(!choice.allHere),
        child: Text(choice.allHere ? 'None on this page' : 'All on this page'),
      ),
      PopupMenuItem(
        enabled: choice.count > 0,
        value: choice.chooseNone,
        child: const Text('None'),
      ),
      // The chosen ones stay chosen on another page.
      const PopupMenuDivider(),
      for (final (:key, :page) in controller.shownPages)
        CheckedPopupMenuItem(
          checked: key == controller.selectionKey,
          value: () => unawaited(controller.openPage(key)),
          child: Text(page.name, maxLines: 1, overflow: TextOverflow.ellipsis),
        ),
    ]);
    action?.call();
  }
}

/// Above the page of one channel whose settings go to all chosen ones.
class SharedSettingsBar extends StatefulWidget {
  final MixerController controller;
  final VoidCallback onDone;
  const SharedSettingsBar({
    super.key,
    required this.controller,
    required this.onDone,
  });

  @override
  State<SharedSettingsBar> createState() => _SharedSettingsBarState();
}

class _SharedSettingsBarState extends State<SharedSettingsBar> {
  ChannelChoice get choice => widget.controller.choice;

  @override
  void initState() {
    super.initState();
    choice.problem.addListener(_tell);
  }

  @override
  void dispose() {
    choice.problem.removeListener(_tell);
    super.dispose();
  }

  void _tell() => _say(choice.problem.value);
  void _say(String? problem) {
    if (problem == null || !mounted) return;
    showConsoleNotice(
      context,
      ConsoleNotice(problem, icon: Icons.block, problem: true),
    );
  }

  Future<void> _pick(BuildContext anchor) async {
    final open = choice.settingsChannel?.key;
    final channel = await showAnchoredMenu<MixerChannel>(anchor, [
      for (final channel in choice.settingsChannels)
        CheckedPopupMenuItem(
          checked: channel.key == open,
          value: channel,
          child: Text(
            channel.name,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ),
    ]);
    if (channel != null && choice.settingsOpen) {
      widget.controller.select(channel);
    }
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge([widget.controller, choice]),
    builder: (context, _) {
      final p = ConsolePalette.of(context);
      final progress = choice.progress;
      final others = choice.settingsChannels.length - 1;
      return Container(
        color: p.selectionFill,
        padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
        child: Row(
          spacing: AppDesign.spaceXs,
          children: [
            Expanded(
              child: Builder(
                builder: (anchor) => ConsoleButton(
                  label: progress == null
                      ? others == 0
                            ? 'This channel only'
                            : 'Also on $others more'
                      : 'Changing ${progress.done + 1} of ${progress.all}',
                  variant: ConsoleButtonVariant.quiet,
                  accent: p.accent,
                  icon: Icons.checklist,
                  alignment: MainAxisAlignment.start,
                  onPressed: () => unawaited(_pick(anchor)),
                ),
              ),
            ),
            ConsoleIconButton(
              label: choice.undoReason ?? 'Undo',
              onPressed: choice.canUndo
                  ? () async => _say(await choice.undo())
                  : null,
              child: const Icon(Icons.undo),
            ),
            ConsoleButton(label: 'Done', onPressed: widget.onDone),
          ],
        ),
      );
    },
  );
}

/// A key with a picture and its name below.
class _PictureKey extends StatelessWidget {
  final String label;
  final String? spoken, reason;

  /// Where [label] does not fit.
  final String? short;
  final Widget picture;
  final bool on;

  /// Does nothing now. It can still say why.
  final bool dim;
  final ConsoleKeyTone tone;
  final VoidCallback? onPressed;
  const _PictureKey({
    required this.label,
    this.spoken,
    this.reason,
    this.short,
    required this.picture,
    this.on = false,
    this.dim = false,
    this.tone = ConsoleKeyTone.accent,
    required this.onPressed,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return Opacity(
      opacity: dim ? p.dimmed(.4) : 1,
      child: ConsoleKey(
        label: label,
        semanticLabel: [spoken ?? label, ?reason].join('. '),
        on: on,
        tone: tone,
        foreground: dim && p.isLight ? p.disabledText : null,
        expand: true,
        horizontalPadding: 0,
        height: AppDesign.touchTarget,
        onPressed: onPressed,
        glyph: Column(
          mainAxisAlignment: MainAxisAlignment.center,
          children: [
            SizedBox(
              height: AppDesign.space2xl - AppDesign.spaceXs,
              child: Center(child: picture),
            ),
            ConsoleFitText([
              label,
              ?short,
            ], style: AppDesign.type(AppDesign.minorText)),
          ],
        ),
      ),
    );
  }
}

class _ColorPicker extends StatelessWidget {
  final MixerController controller;
  final ValueChanged<String?> onDone;
  const _ColorPicker(this.controller, {required this.onDone});

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final choice = controller.choice;
    final now = choice.color;
    return SingleChildScrollView(
      padding: const EdgeInsets.all(AppDesign.spaceMd),
      child: Wrap(
        spacing: AppDesign.spaceXs,
        runSpacing: AppDesign.spaceXs,
        children: [
          for (final color in choice.colors)
            Semantics(
              button: true,
              selected: color.value == now,
              label: color.label,
              child: InkWell(
                borderRadius: AppDesign.radius,
                onTap: () async {
                  Navigator.pop(context);
                  onDone(await choice.setColor(color.value));
                },
                child: Container(
                  width: AppDesign.touchTarget,
                  height: AppDesign.touchTarget,
                  alignment: Alignment.center,
                  decoration: BoxDecoration(
                    borderRadius: AppDesign.radius,
                    border: Border.all(
                      width: 2,
                      color: color.value == now ? p.text : Colors.transparent,
                    ),
                  ),
                  child: ChannelColorChip(color, size: AppDesign.space2xl),
                ),
              ),
            ),
        ],
      ),
    );
  }
}

class _GroupPicker extends StatelessWidget {
  final MixerController controller;
  final ValueChanged<String?> onDone;
  const _GroupPicker(this.controller, {required this.onDone});

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final choice = controller.choice;
    return ListenableBuilder(
      listenable: Listenable.merge([controller, choice]),
      builder: (context, _) {
        final count = choice.count;
        return SingleChildScrollView(
          padding: const EdgeInsets.all(AppDesign.spaceMd),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            spacing: AppDesign.spaceXs,
            children: [
              if (choice.newGroup != null)
                ConsoleKey(
                  label: 'Group fader',
                  semanticLabel: 'Group fader for $count channels',
                  expand: true,
                  trailing: const SizedBox.square(
                    dimension: AppDesign.space2xl,
                    child: PiecePicture(PieceKind.group),
                  ),
                  onPressed: choice.progress != null
                      ? null
                      : () {
                          Navigator.pop(context);
                          choice.makeGroup();
                        },
                ),
              for (final group in choice.groups)
                ConsoleKey(
                  label: group.label,
                  semanticLabel:
                      '${group.label}, ${group.inIt} of $count in it',
                  toggle: true,
                  on: group.inIt == count,
                  expand: true,
                  trailing: Text(
                    '${group.inIt}/$count',
                    style: AppDesign.type(
                      AppDesign.caption,
                      color: group.inIt == count ? p.onAccent : p.mutedText,
                    ),
                  ),
                  onPressed: choice.progress != null
                      ? null
                      : () async => onDone(
                          await choice.setGroup(group.id, group.inIt != count),
                        ),
                ),
            ],
          ),
        );
      },
    );
  }
}

/// Moves all levels together. What is between them stays.
class _LevelSteps extends StatelessWidget {
  final MixerController controller;
  final ValueChanged<String?> onDone;
  const _LevelSteps(this.controller, {required this.onDone});

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.all(AppDesign.spaceMd),
    child: Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        ListenableBuilder(
          listenable: controller.choice,
          builder: (context, _) {
            final moved = controller.choice.movedLevels.round();
            return ConsoleText(
              '${moved > 0 ? '+' : ''}$moved dB',
              role: ConsoleTextRole.sectionTitle,
            );
          },
        ),
        ConsoleText(
          controller.master.name,
          role: ConsoleTextRole.caption,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
        ),
        const SizedBox(height: AppDesign.spaceSm),
        Row(
          spacing: AppDesign.spaceXs,
          children: [
            for (final by in const [-3, -1, 1, 3])
              Expanded(
                child: ConsoleKey(
                  label: by > 0 ? '+$by' : '−${-by}',
                  semanticLabel: '${by > 0 ? 'Up' : 'Down'} ${by.abs()} dB',
                  expand: true,
                  horizontalPadding: 0,
                  onPressed: () =>
                      onDone(controller.choice.moveLevels(by.toDouble())),
                ),
              ),
          ],
        ),
      ],
    ),
  );
}
