/// What a tap, a double tap or a hold on the name of a channel strip does.
enum NameAction {
  settings('Channel settings'),
  icon('Change icon'),
  channel('Open channel'),
  mute('Mute'),
  solo('Solo'),
  layout('Edit layout'),
  choose('Choose several'),
  select('Select only'),
  none('Nothing');

  final String label;
  const NameAction(this.label);

  static NameAction read(String? name, NameAction fallback) =>
      values.where((action) => action.name == name).firstOrNull ?? fallback;
}

typedef NameGestures = ({NameAction tap, NameAction doubleTap, NameAction hold});

/// What the names do until someone chooses.
const NameGestures standardNameGestures = (
  tap: NameAction.settings,
  doubleTap: NameAction.none,
  hold: NameAction.icon,
);
