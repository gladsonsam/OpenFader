import 'dart:math' as math;

import 'package:flutter/semantics.dart';
import '../../palette.dart';
import '../../design.dart';
import 'package:material_ui/material_ui.dart';
import '../controller.dart';
import '../design.dart';
import '../icons.dart';
import '../../widgets/channel_symbol.dart';
import '../../core/channel_icon.dart';

/// Per-channel identity colour shared by the strip's top bar and nameplate:
/// the provider's native colour when it has one, otherwise a stable tape
/// colour per channel. It is never derived from the selected output.
Color mixerTapeColor(ConsolePalette palette, MixerChannel channel) =>
    channel.master && channel.colorChoice == null
        ? palette.bus
        : channel.colorChoice != null
            ? channel.colorChoice!.rgb == null
                ? palette.panel
                : Color(0xff000000 | channel.colorChoice!.rgb!)
            : palette.tapes[(channel.channel ?? 0) % palette.tapes.length];

class MixerNameplate extends StatelessWidget {
  final MixerChannel channel;
  final double iconHeight, nameHeight, nameOffset, fontSize;
  final double artworkLift;
  final bool compact;
  final bool readOnly;
  final bool showArtwork;
  final bool showNumber;
  final bool allowNameWrap;
  final VoidCallback onSelect, onOpen;
  final void Function(BuildContext, Rect, {required bool icons})? onRename;
  final ValueChanged<BuildContext>? onOpenAt;
  const MixerNameplate(
      {super.key,
      required this.channel,
      required this.iconHeight,
      this.artworkLift = 0,
      this.compact = false,
      this.readOnly = false,
      this.showArtwork = true,
      this.showNumber = true,
      this.allowNameWrap = false,
      this.nameHeight = 36,
      this.nameOffset = 86,
      this.fontSize = 17,
      required this.onSelect,
      required this.onOpen,
      this.onRename,
      this.onOpenAt});
  @override
  Widget build(BuildContext context) => Semantics(
      button: !readOnly,
      selected: channel.selected,
      customSemanticsActions: onRename == null
          ? null
          : {
              const CustomSemanticsAction(label: 'Channel settings'): () =>
                  _rename(context),
              const CustomSemanticsAction(label: 'Change icon'): () =>
                  _rename(context, icons: true),
            },
      label: '${channel.name}, channel ${channel.number}',
      child: GestureDetector(
          onTap: readOnly ? null : () {
            onSelect();
            if (onOpenAt != null) {
              onOpenAt!(context);
            } else if (onRename != null) {
              _rename(context);
            } else {
              onOpen();
            }
          },
          onLongPress: onRename == null ? null : () => _rename(context, icons: true),
          onSecondaryTap: onRename == null ? null : () => _rename(context, icons: true),
          behavior: HitTestBehavior.opaque,
          child: LayoutBuilder(builder: (context, box) {
            final sx = box.maxWidth / (compact ? 104.2 : 192.2);
            final tape = mixerTapeColor(ConsolePalette.of(context), channel);
            // The number overlays the top-left corner; it consumes no artwork
            // row. Center the icon with equal clearance above and below it.
            final identityHeight = math.min(iconHeight, nameOffset);
            final numberHeight =
                math.min(identityHeight, (compact ? 20 : 26) * sx);
            final tabHeight = math.min(identityHeight, (compact ? 18 : 26) * sx);
            final artworkSize = math.min((compact ? 48 : 86) * sx,
                math.max(0.0, identityHeight - AppDesign.spaceXs * 2));
            const wrappedLineHeight = 1.1;
            final wrapName = allowNameWrap &&
                MediaQuery.textScalerOf(context).scale(fontSize) *
                        wrappedLineHeight * 2 <=
                    nameHeight;
            return Stack(clipBehavior: Clip.none, children: [
              if (showNumber && !channel.master)
                Positioned(
                    left: (compact ? 10 : 12) * sx,
                    right: (compact ? 10 : 12) * sx,
                    top: 0,
                    height: numberHeight,
                    child: Align(
                        alignment: Alignment.topLeft,
                        child: FittedBox(
                            fit: BoxFit.scaleDown,
                            alignment: Alignment.centerLeft,
                            child: Text(channel.number,
                                maxLines: 1,
                                style: mixerType(context, AppDesign.minorText,
                                    color: ConsolePalette.of(context).mutedText,
                                    weight: FontWeight.w600))))),
              if (showArtwork)
                Positioned(
                    left: 0,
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
              Positioned(
                  left: 0,
                  right: 0,
                  top: nameOffset,
                  height: nameHeight,
                  child: ColoredBox(
                      color: tape,
                      child: Padding(
                          padding: EdgeInsets.symmetric(
                              horizontal: allowNameWrap ? AppDesign.spaceXs : 0),
                          child: Center(
                              child: Text(channel.name,
                                  maxLines: wrapName ? 2 : 1,
                                  textAlign: TextAlign.center,
                                  overflow: TextOverflow.ellipsis,
                                  style: mixerType(context, fontSize,
                                      color: ConsolePalette.of(context)
                                          .inkOn(tape),
                                      weight: FontWeight.w600).copyWith(
                                          height: wrapName ? wrappedLineHeight : null)))))),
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
                                    color:
                                        ConsolePalette.of(context).inkOn(tape),
                                    weight: FontWeight.w700))))),
            ]);
          })));

  void _rename(BuildContext context, {bool icons = false}) {
    final box = context.findRenderObject() as RenderBox?;
    if (box == null) return;
    onRename?.call(
        context, icons ? Offset.zero & box.size : Rect.fromLTWH(0, nameOffset, box.size.width, nameHeight),
        icons: icons);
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
