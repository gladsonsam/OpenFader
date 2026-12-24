import 'dart:math' as math;

import 'package:flutter/semantics.dart';
import '../../ui/controls/console_focus.dart';
import '../../palette.dart';
import '../../design.dart';
import '../../ui/text/console_fit_text.dart';
import 'package:material_ui/material_ui.dart';
import '../controller.dart';
import '../design.dart';
import '../geometry.dart';
import '../icons.dart';
import '../../widgets/channel_symbol.dart';
import '../../core/channel_icon.dart';
import '../../core/channel_name.dart' show ChannelColorChoice;
import '../../core/name_action.dart';
import '../mixer_layers.dart' show MixerLayer;

/// Per-channel identity colour shared by the strip's top bar and nameplate:
/// the provider's native colour when it has one, otherwise a stable tape
/// colour per channel. It is never derived from the selected output. A colour
/// that is still being read is not shown as another one.
Color mixerTapeColor(ConsolePalette palette, MixerChannel channel) =>
    channel.spacer || channel.colorPending
        ? palette.panel
        : channel.master && channel.colorChoice == null
        ? palette.bus
        : channel.colorChoice != null
            ? _nativeColor(channel.colorChoice!) ?? palette.panel
            : palette.tapes[(channel.channel ?? 0) % palette.tapes.length];

Color? _nativeColor(ChannelColorChoice choice) =>
    choice.rgb == null ? null : Color(0xff000000 | choice.rgb!);

/// The colour of the output [id], as the main strip has it in that mix. Muted
/// where it has none, or while it is read.
Color mixerMixColor(
    ConsolePalette palette, MixerController controller, String id) {
  final store = controller.store;
  final at = store.mixChannel(id);
  final choice = at == null ? null : store.channelColorChoice(at);
  if (choice == null && (at == null || !store.identityPending(at, 'color'))) {
    return palette.bus;
  }
  return choice == null
      ? palette.mutedText
      : _nativeColor(choice) ?? palette.mutedText;
}

/// The colour and the name of the open mix, over a strip that stands without
/// the main strip beside it. Nothing where there is only one mix.
class OpenMixName extends StatelessWidget {
  final MixerController controller;
  const OpenMixName(this.controller, {super.key});

  static const height = AppDesign.space2xl - AppDesign.spaceXs;

  @override
  Widget build(BuildContext context) {
    final rows = controller.store.busRows;
    final open = rows.where((row) => row.active).firstOrNull;
    if (open == null || rows.length < 2) return const SizedBox.shrink();
    final palette = ConsolePalette.of(context);
    final name = open.remembered ?? open.name;
    return Semantics(
      container: true,
      label: 'Open mix, $name',
      excludeSemantics: true,
      child: Container(
        height: height,
        decoration: BoxDecoration(
          color: palette.masterBody,
          border: Border(
            right: BorderSide(
              color: palette.stripDivider,
              width: palette.stripDividerWidth,
            ),
          ),
        ),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            SizedBox(
              height: AppDesign.spaceSm,
              child: ColoredBox(
                color: mixerMixColor(palette, controller, open.id),
              ),
            ),
            Expanded(
              child: Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: AppDesign.spaceSm,
                ),
                child: Center(
                  child: ConsoleFitText(
                    [name],
                    style: mixerType(
                      context,
                      AppDesign.smallLabel,
                      weight: FontWeight.w600,
                    ).copyWith(height: 1),
                  ),
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// The colour chosen for a page.
Color? mixerPageColor(ConsolePalette palette, MixerLayer page) =>
    page.color == null
        ? null
        : palette.tapes[page.color! % palette.tapes.length];

/// A page's colour beside its name.
class PageMark extends StatelessWidget {
  final Color color;
  final double height;
  const PageMark(this.color, {super.key, this.height = AppDesign.space2xl});

  @override
  Widget build(BuildContext context) => Container(
        width: AppDesign.spaceXs,
        height: height,
        decoration:
            BoxDecoration(
                color: ConsolePalette.of(context).readable(color),
                borderRadius: AppDesign.radius),
      );
}

/// The names of the strips on screen, which all have one text size.
class StripNames extends InheritedWidget {
  final ConsoleSharedFit fit;
  const StripNames({super.key, required this.fit, required super.child});

  static ConsoleSharedFit? of(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<StripNames>()?.fit;

  @override
  bool updateShouldNotify(StripNames oldWidget) => fit != oldWidget.fit;
}

class MixerNameplate extends StatelessWidget {
  final MixerChannel channel;
  final List<MixerMember> members;
  final double iconHeight, nameHeight, nameOffset, fontSize;
  final double artworkLift;

  /// Between the name and the sides.
  final double nameInset;
  final bool compact;
  final bool readOnly;
  final bool showArtwork;
  final bool showNumber;
  final VoidCallback onSelect;

  /// Null for a strip whose page would be empty.
  final VoidCallback? onOpen;
  final void Function(BuildContext, Rect, {required bool icons})? onRename;
  final ValueChanged<BuildContext>? onOpenAt;

  /// What a tap does, where that is not to open the channel.
  final String? opens;

  /// Which action a gesture starts, and what mute and solo do.
  final NameGestures gestures;
  final VoidCallback? onMute, onSolo, onEditLayout, onChoose;

  /// Shows the channels of a DCA. Holding does it unless the user chose
  /// something else for that.
  final VoidCallback? onMembers;
  const MixerNameplate(
      {super.key,
      required this.channel,
      this.members = const [],
      required this.iconHeight,
      this.artworkLift = 0,
      this.compact = false,
      this.readOnly = false,
      this.showArtwork = true,
      this.showNumber = true,
      this.nameHeight = 36,
      this.nameOffset = 86,
      this.fontSize = 17,
      this.nameInset = AppDesign.spaceXs,
      required this.onSelect,
      required this.onOpen,
      this.onRename,
      this.onOpenAt,
      this.opens,
      this.gestures = standardNameGestures,
      this.onMute,
      this.onSolo,
      this.onEditLayout,
      this.onChoose,
      this.onMembers});
  void _tap(BuildContext context) {
    onSelect();
    if (onOpenAt != null) {
      onOpenAt!(context);
    } else {
      _action(context, gestures.tap)?.call();
    }
  }

  @override
  Widget build(BuildContext context) => Semantics(
      button: !readOnly,
      selected: channel.selected,
      explicitChildNodes: members.length > 1,
      container: true,
      customSemanticsActions: onRename == null
          ? null
          : {
              const CustomSemanticsAction(label: 'Channel settings'): () =>
                  _rename(context),
              const CustomSemanticsAction(label: 'Change icon'): () =>
                  _rename(context, icons: true),
              const CustomSemanticsAction(label: 'Show its channels'):
                  ?onMembers,
            },
      onTapHint: readOnly ? null : opens,
      label: [
        channel.shownName,
        if (channel.rememberedName != null) 'name from last time',
        if (channel.master)
          'output'
        else
          'channel ${members.where((m) => m.active).singleOrNull?.number ?? channel.number}',
      ].join(', '),
      onTap: readOnly ? null : () => _tap(context),
      onLongPress: _hold(context),
      child: ConsoleFocus(onTap: readOnly ? null : () => _tap(context), onHold: _hold(context), child: GestureDetector(
          excludeFromSemantics: true,
          onTap: readOnly ? null : () => _tap(context),
          // With nothing to wait for, a single tap answers at once.
          onDoubleTap: _action(context, gestures.doubleTap),
          onLongPress: _hold(context),
          onSecondaryTap: _hold(context),
          behavior: HitTestBehavior.opaque,
          // All of it is told already, but for the numbers of a pair.
          child: ExcludeSemantics(excluding: members.length <= 1, child: LayoutBuilder(builder: (context, box) {
            final sx = box.maxWidth / (compact ? 104.2 : 192.2);
            final palette = ConsolePalette.of(context);
            final hue = mixerTapeColor(palette, channel);
            final contrast = palette.inkOn(hue);
            final inverted = channel.colorChoice?.inverted == true;
            final tape = inverted ? contrast : hue;
            final ink = inverted ? hue : contrast;
            // The number overlays the top-left corner; it consumes no artwork
            // row. Center the icon with equal clearance above and below it.
            final identityHeight = math.min(iconHeight, nameOffset);
            final numberHeight = math.min(
              identityHeight,
              members.length > 1
                  ? AppDesign.touchTarget
                  : (compact ? 20 : 26) * sx,
            );
            final tabHeight = math.min(identityHeight, (compact ? 18 : 26) * sx);
            // Two linked numbers leave the middle to the icon, where it fits.
            final paired = members.length > 1;
            final middle = paired && showArtwork &&
                    box.maxWidth >= AppDesign.touchTarget * 1.5
                ? box.maxWidth / 3
                : 0.0;
            final large = box.maxWidth > MixerGeometry.maxStripWidth;
            final artworkSize = math.min((compact ? 64 : large ? 112 : 86) * sx, math.min(
                paired ? middle : double.infinity,
                math.max(0.0, identityHeight - AppDesign.spaceXs * 2)));
            final nameStyle = mixerType(context, fontSize,
                color: ink, weight: FontWeight.w600);
            final names =
                StripNames.of(context) ?? ConsoleSharedFit({channel.shownName});
            final nameSize = names.size(
                context, nameStyle, box.maxWidth - 2 * nameInset);
            final numbered = showNumber &&
                !channel.master &&
                members.isEmpty &&
                channel.showsNumber;
            final numberStyle = mixerType(context, AppDesign.minorText,
                color: palette.mutedText, weight: FontWeight.w600);
            final numberInset = (compact ? 10 : 12) * sx;
            final numberWidth = numbered
                ? consoleTextWidth(context, channel.number, numberStyle)
                : 0.0;
            // A label such as "BUS 1" would lie over the icon. It stands
            // beside a chosen icon, and in place of the general one.
            final labelled = numbered &&
                showArtwork &&
                numberInset + numberWidth > (box.maxWidth - artworkSize) / 2;
            final drawn = showArtwork &&
                (!labelled ||
                    channel.icon.selection.kind !=
                        ChannelIconKind.followProvider);
            return Stack(clipBehavior: Clip.none, children: [
              if (numbered)
                Positioned(
                    left: numberInset,
                    right: numberInset,
                    top: labelled ? AppDesign.spaceXs - artworkLift : 0,
                    height: labelled
                        ? math.max(0, identityHeight - AppDesign.spaceXs * 2)
                        : numberHeight,
                    child: Align(
                        alignment: labelled
                            ? drawn
                                ? Alignment.centerLeft
                                : Alignment.center
                            : Alignment.topLeft,
                        child: Text(channel.number,
                            maxLines: 1,
                            softWrap: false,
                            overflow: TextOverflow.ellipsis,
                            style: numberStyle))),
              if (drawn)
                Positioned(
                    left: labelled
                        ? numberInset + numberWidth + AppDesign.spaceXs
                        : 0,
                    right: 0,
                    top: AppDesign.spaceXs - artworkLift,
                    height: math.max(0, identityHeight - AppDesign.spaceXs * 2),
                    child: Center(
                        child: SizedBox.square(
                            dimension: artworkSize,
                            child: ClipRect(
                                child: channel.master &&
                                        channel.icon.selection.kind ==
                                            ChannelIconKind.followProvider
                                    ? const MixerMainArtwork()
                                    : ChannelIconArtwork(channel.icon))))),
              if (members.isNotEmpty)
                Positioned(
                    left: 1,
                    right: 1,
                    top: 0,
                    height: numberHeight,
                    child: _MemberNumbers(members, middle: middle)),
              Positioned(
                  left: 0,
                  right: 0,
                  top: nameOffset,
                  height: nameHeight,
                  child: ExcludeSemantics(child: ColoredBox(
                      color: tape,
                      child: Padding(
                          padding: EdgeInsets.symmetric(
                              horizontal: nameInset),
                          child: Center(
                              child: Opacity(
                                  opacity: channel.rememberedName == null
                                      ? 1
                                      : AppDesign.lastKnownOpacity,
                                  child: Text(channel.shownName,
                                      maxLines: 1,
                                      softWrap: false,
                                      overflow: TextOverflow.ellipsis,
                                      style: nameStyle.copyWith(
                                          fontSize: nameSize)))))))),
              if (showNumber && channel.master)
                Positioned(
                    right: 0,
                    top: nameOffset - tabHeight,
                    child: ClipPath(
                        clipper: _BusTabClipper(),
                        child: Container(
                            color: tape,
                            padding: EdgeInsets.fromLTRB(18 * sx, 0, 9 * sx, 0),
                            height: tabHeight,
                            alignment: Alignment.center,
                            child: Text(channel.number,
                                style: mixerType(
                                    context, (compact ? 10 : 14) * sx,
                                    color: ink,
                                    weight: FontWeight.w700))))),
            ]);
          }))),));

  VoidCallback? _hold(BuildContext context) =>
      !readOnly && gestures.hold == standardNameGestures.hold
          ? onMembers ?? _action(context, gestures.hold)
          : _action(context, gestures.hold);

  VoidCallback? _action(BuildContext context, NameAction action) =>
      readOnly
          ? null
          : switch (action) {
              NameAction.settings =>
                onRename == null ? onOpen : () => _rename(context),
              NameAction.icon => onRename == null
                  ? null
                  : () => _rename(context, icons: true),
              NameAction.channel => onOpen,
              NameAction.mute => onMute,
              NameAction.solo => onSolo,
              NameAction.layout => onEditLayout,
              NameAction.choose => onChoose,
              NameAction.select || NameAction.none => null,
            };

  void _rename(BuildContext context, {bool icons = false}) {
    final box = context.findRenderObject() as RenderBox?;
    if (box == null) return;
    onRename?.call(
        context, icons ? Offset.zero & box.size : Rect.fromLTWH(0, nameOffset, box.size.width, nameHeight),
        icons: icons);
  }
}

class _MemberNumbers extends StatelessWidget {
  final List<MixerMember> members;
  final double middle;
  const _MemberNumbers(this.members, {this.middle = 0});

  Widget _number(BuildContext context, MixerMember member, {bool first = false}) {
    final p = ConsolePalette.of(context);
    final badge = Container(
        margin: middle == 0
            ? const EdgeInsets.symmetric(horizontal: 5)
            : EdgeInsets.only(
                left: first ? AppDesign.spaceXs : middle / 2,
                right: first ? middle / 2 : AppDesign.spaceXs),
        height: 23,
        decoration: BoxDecoration(
            color: member.active ? p.selectionFill : p.well,
            borderRadius: BorderRadius.circular(6),
            border: Border.all(
                color: member.active ? p.selectedLine : p.linePanel)),
        alignment: Alignment.center,
        child: FittedBox(
            fit: BoxFit.scaleDown,
            child: Text(member.number,
                style: mixerType(context, 14,
                    color: member.active ? p.text : p.mutedText,
                    weight: FontWeight.w600))));
    return Expanded(
        child: Semantics(
            container: true,
            button: true,
            selected: member.active,
            inMutuallyExclusiveGroup: true,
            label: 'Linked channel ${member.number}${member.name.isEmpty ? '' : ', ${member.name}'}',
            onTap: member.select,
            child: ExcludeSemantics(
                child: InkWell(
                    onTap: member.select,
                    onLongPress: member.select,
                    child: Center(child: badge)))));
  }

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    if (members.length == 1) {
      return ExcludeSemantics(child: FittedBox(
          fit: BoxFit.scaleDown,
          child: Row(mainAxisSize: MainAxisSize.min, children: [
            Text(members.single.number,
                style: mixerType(context, 14, color: palette.mutedText)),
            const SizedBox(width: 4),
            Icon(Icons.link, size: 14, color: palette.mutedText),
          ])));
    }
    return Stack(children: [
      Row(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
        for (final member in members)
          _number(context, member, first: member == members.first),
      ]),
      if (middle == 0) IgnorePointer(
          child: Center(
              child: Icon(Icons.link, size: 12, color: palette.mutedText))),
    ]);
  }
}

class _BusTabClipper extends CustomClipper<Path> {
  @override
  Path getClip(Size size) => Path()
    ..moveTo(size.height * .78, 0)
    ..lineTo(size.width, 0)
    ..lineTo(size.width, size.height)
    ..lineTo(0, size.height)
    ..close();
  @override
  bool shouldReclip(_BusTabClipper oldClipper) => false;
}
