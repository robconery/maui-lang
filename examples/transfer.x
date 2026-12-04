module Transfer
  owns Transfer
    id         Id
    amount     Money
    source_id  Id
    target_id  Id
    status     pending | sent
  uses Account, Money
  port Transfers
    command save transfer

command send transfer, from: source is Account, to: target is Account
  writes Transfers
  expects 500 a day
  requires transfer.status == pending
  requires source.id == transfer.source_id
  requires target.id == transfer.target_id
  requires source.id != target.id
  requires target.status == open
  requires Account.can_withdraw transfer.amount, from: source
  ensures  transfer.status == sent
  example
    given transfer.amount == 30
    given source.balance == 100
    given target.balance == 5
    send transfer, from: source, to: target
    then source.balance == 70 and target.balance == 35
  example same account on both sides
    given source.id == target.id
    send transfer, from: source, to: target
    then rejected
  example not enough money
    given transfer.amount == 500
    given source.balance == 100
    send transfer, from: source, to: target
    then rejected
  does
    Account.withdraw transfer.amount, from: source
    Account.deposit transfer.amount, to: target
    Transfers.save transfer with status: sent
