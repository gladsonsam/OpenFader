part of 'layout_panel.dart';

/// Which channels are on the page.
class _ChannelsTab extends StatelessWidget {
  final MixerController controller;
  final LayoutGestures gestures;
  final LayoutDrag? Function(MixerChannel channel, Offset at) onCarry;
  const _ChannelsTab(this.controller, this.gestures, this.onCarry);

  @override
  Widget build(BuildContext context) {
    final edit = controller.edit;
    final options = controller.pageOptions;
    final known = {for (final option in controller.layerChannels) option.key};
    final keys = edit.pageKeys;
    final shown = keys.toSet();
    final missing = <String, List<String>>{};
    for (final key in keys) {
      if (known.contains(key) || isSpace(key)) continue;
      (missing[controller.missingReason(key)] ??= []).add(key);
    }
    const least = AppDesign.touchTarget + AppDesign.spaceLg;
    const height = AppDesign.controlHeight + AppDesign.spaceLg;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        for (final kind in StripKind.values)
          if ([
                for (final channel in options)
                  if (controller.stripKind(channel) == kind) channel,
              ]
              case final channels when channels.isNotEmpty) ...[
            _Heading(
              kind.label,
              actions: [
                for (final (label, on) in const [
                  ('All', true),
                  ('None', false),
                ])
                  ConsoleButton(
                    label: label,
                    size: ConsoleButtonSize.compact,
                    variant: ConsoleButtonVariant.quiet,
                    onPressed:
                        channels.every(
                          (channel) => shown.contains(channel.key) == on,
                        )
                        ? null
                        : () => edit.showChannels([
                            for (final channel in channels) channel.key,
                          ], on),
                  ),
              ],
            ),
            _Tiles(
              least: least,
              children: [
                for (final channel in channels)
                  Builder(
                    builder: (context) => Listener(
                      onPointerDown: (event) => gestures.press(
                        context,
                        event,
                        (at) => onCarry(channel, at),
                        axis: event.kind == PointerDeviceKind.mouse
                            ? null
                            : Axis.horizontal,
                        patient: true,
                      ),
                      child: _ChannelTile(
                        channel,
                        on: shown.contains(channel.key),
                        onTap: () => edit.showChannel(
                          channel.key,
                          !shown.contains(channel.key),
                        ),
                      ),
                    ),
                  ),
              ],
            ),
          ],
        const _Heading('Between strips'),
        _Tiles(
          least: least,
          children: [
            Builder(
              builder: (context) => Listener(
                onPointerDown: (event) => gestures.press(
                  context,
                  event,
                  (at) => onCarry(edit.newSpace, at),
                  axis: event.kind == PointerDeviceKind.mouse
                      ? null
                      : Axis.horizontal,
                  patient: true,
                ),
                child: _ChannelTile(
                  edit.newSpace,
                  label: 'Add a space',
                  onTap: () => edit.addSpace(const []),
                ),
              ),
            ),
          ],
        ),
        // On the page, but not on screen now. A tap takes it off the page.
        for (final MapEntry(key: reason, value: keys) in missing.entries) ...[
          _Heading(reason),
          _Tiles(
            least: least,
            children: [
              for (final key in keys)
                _Tile(
                  label: 'Remove ${controller.musicianStripName(key)}. $reason',
                  height: height,
                  caption: controller.musicianStripName(key),
                  onTap: () => edit.showChannel(key, false),
                  child: const Icon(Icons.link_off, size: AppDesign.iconSize),
                ),
            ],
          ),
        ],
      ],
    );
  }
}
