part of 'layout_panel.dart';

/// Which channels a musician sees in the open mix, and which one is theirs. A
/// tap shows or hides one.
Future<void> showMonitorChannels(
  BuildContext anchor,
  MixerController controller,
) => showAnchoredPopover<void>(
  label: 'Monitor sources',
  anchor,
  (_) => ListenableBuilder(
    listenable: controller,
    builder: (context, _) {
      final options = controller.monitorOptions;
      Widget all(String label, bool on) => ConsoleButton(
        label: label,
        size: ConsoleButtonSize.compact,
        variant: ConsoleButtonVariant.quiet,
        onPressed: options.every((option) => option.shown == on)
            ? null
            : () => controller.showMonitorSources([
                for (final option in options) option.channel.key,
              ], on),
      );
      return SingleChildScrollView(
        primary: false,
        padding: AppDesign.panelPadding,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            ConsoleSections(
              children: [
                ConsoleSelectRow<String?>(
                  label: 'Me',
                  value: controller.monitorMe,
                  options: [
                    (null, 'None'),
                    for (final (:channel, shown: _) in options)
                      (channel.key, channel.name),
                  ],
                  onChanged: controller.setMonitorMe,
                ),
              ],
            ),
            _Heading(
              'Channels you see',
              actions: [all('All', true), all('None', false)],
            ),
            _Tiles(
              least: AppDesign.touchTarget + AppDesign.spaceLg,
              children: [
                for (final (:channel, :shown) in options)
                  _ChannelTile(
                    channel,
                    on: shown,
                    onTap: () =>
                        controller.showMonitorSources([channel.key], !shown),
                  ),
              ],
            ),
          ],
        ),
      );
    },
  ),
);

/// Opens [showMonitorChannels]. Marked while a channel is hidden.
class MonitorChannelsButton extends StatelessWidget {
  final MixerController controller;
  const MonitorChannelsButton(this.controller, {super.key});

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: controller,
    builder: (context, _) {
      final some = controller.monitorOptions.any((option) => !option.shown);
      return ConsoleIconButton(
        label: 'Choose channels',
        filled: true,
        selected: some,
        onPressed: () => showMonitorChannels(context, controller),
        child: Icon(
          some ? Icons.visibility_off_outlined : Icons.visibility_outlined,
          size: AppDesign.iconSize,
          color: ConsolePalette.of(context).mutedText,
        ),
      );
    },
  );
}
