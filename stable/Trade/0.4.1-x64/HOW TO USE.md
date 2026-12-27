# Cosmos Trade: how to use

Cosmos Trade lets you buy and sell shares, coins and gold with play money. **No real order is ever sent**: the app can only
read prices, and all trades are worked out and kept on this PC.

It is for learning and trying things out. It isn't investment advice, and it isn't made by or connected to Alpaca or xaus.com.

## Start

1. Keep `GalaxyTrade.exe` and `libunwind.dll` together in one folder.
2. Double-click `GalaxyTrade.exe`. You start with $100,000 of play money.

There are two accounts, switched at the top left:

- **Real prices**: gold (XAU/USD), Bitcoin and other coins work right away. US shares need a free key, see below.
- **Practice**: eight made-up companies. Their prices are invented on this PC, always move and work without internet.

### US shares: get the free key (once)

1. Open <https://app.alpaca.markets/signup> and make an account. An email address is enough for a paper account; you
   don't have to open an account for real money.
2. Switch to the **paper** account there and choose **Generate** under **API Keys**.
3. In Cosmos Trade open **Settings**, paste the key (it begins with `PK`) and its secret, and choose **Connect**.

The key is stored encrypted for your Windows account and is sent only to Alpaca. Keys of accounts with real money are
refused.

## Buying and selling

- Tap a share, a coin or gold under **Markets**, or search by name or symbol. The star keeps it on your list,
  which can also be sorted by the best or worst day.
- **Now** buys or sells at the current price. While the US exchange is closed, the order waits for it to open.
- **Limit** buys at your price or lower, or sells at your price or higher.
- **Stop** sells when the price falls to your mark (to limit a loss), or buys when it rises to it.
- Enter a number of shares or an amount in dollars. Parts of a share are fine.
- Waiting orders are under **Orders**. Orders for shares can be limited to one trading day.
- You can close the app. At the next start it looks up what the prices did in the meantime and carries out the orders
  that would have been met.
- **Orders > Save as a table** writes your history as a `.csv` file for Excel.
- **Settings > New account** starts over, with any amount of play money and, if you like, a fee for every trade.

## The chart

- Zoom in and out with the mouse wheel, two fingers on the touchpad or touchscreen, the buttons **−** and **+**, or the
  keys − and +. With the wheel or two fingers it zooms at the place you point to.
- Drag the chart to move through time. You can go back up to ten years, if the source has prices that old.
- **Averages** draws the average price of the last 20 and the last 50 bars, **RSI** a strip below that shows from 0 to 100
  how strongly the price rose or fell in the last 14 bars. How much time a bar covers depends on the zoom: point at the
  buttons to see it.
- Your price alerts and waiting orders are dashed lines in the chart.
- Double-click the chart, or choose **1D** to **5Y**, to see a whole period again.

## Price alerts

Open a market, type a price under **Price alerts** and choose **Set**. Windows tells you once the price has risen or
fallen to it, and a click on the message opens the market. Cosmos Trade has to be open for this; minimized is enough. If it
was closed, it compares the price at the next start. All alerts are listed under **Orders**.

Windows also tells you when a waiting order is carried out while you are doing something else.

## With Cosmos AI

Cosmos AI can use Cosmos Trade while it is open: read prices and charts, open a market, change the period and the zoom, and
place or cancel orders. These are the same play-money orders as your own, and they show up under **Orders**. It works only
between the two apps on this PC and for your Windows account. This needs a version of Cosmos AI that knows Cosmos Trade.

## The race

Under **Race** Cosmos AI trades against a simple rule and against just holding. Each starts with $10,000 of play money of
its own, a third each for Bitcoin, Ether and gold. Your accounts aren't touched.

- Choose **Start the race**. Cosmos AI then decides once a day by itself, from 01:00 in Germany in winter (02:00 in
  summer), as soon as it can. It opens Cosmos Trade for that without a window and closes it again.
- All three trade in the same moment at the same price, for 0.15 % a trade. On a day when the PC is off or Cosmos AI
  can't decide, nobody trades. Gold is skipped while it is closed.
- The rule buys when the price is above its 20-day average and the RSI (14 days) is above 50, and sells when the price
  falls below the average.
- This needs Cosmos AI 0.13.0 or newer. A few weeks can be luck and say little about who is better.

## Good to know

- Gold is the price of one troy ounce in dollars, from the free service <https://xaus.com>. It is a middle price, new every
  30 seconds: a broker would add a spread. Gold trades from Monday 00:00 to Friday 23:00 in Germany, with a break
  from 23:00 to 24:00 every day.
- Some gold charts follow gold futures and are moved to the spot price. A line below the chart says so.
- Share prices are live prices from one exchange, IEX. They can differ by some cents from the big exchanges, and shares
  that are rarely traded there update less often. Regular US hours are 15:30 to 22:00 in Germany.
- Charts longer than a day use the prices of all US exchanges, 15 minutes late.
- Everything is in US dollars. Splits and dividends are booked; taxes are not.
- An order always fills completely, however large it is. In reality a large order moves the price.
- You can only sell what you own (no short selling), and there are no options or loans.

## Your data

Everything is in `%LOCALAPPDATA%\GalaxyStudio\Trade`. The log there never contains your key.
