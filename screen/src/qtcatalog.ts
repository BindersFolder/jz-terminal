import type { QtIndMeta } from "./qtcharts";

// Static 89-indicator catalog matching crates/qtmath/src/maths/builtin_meta.json and crates/web/src/qt.rs.
export const QT_CATALOG: readonly QtIndMeta[] = [
  {
    "id": "sma",
    "name": "Moving Average (SMA)",
    "category": "averages",
    "overlay": true,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 20
      },
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "close"
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "ema",
    "name": "Exponential Moving Average (EMA)",
    "category": "averages",
    "overlay": true,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 9
      },
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "close"
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "wma",
    "name": "Weighted Moving Average (WMA)",
    "category": "averages",
    "overlay": true,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 20
      },
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "close"
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "vwma",
    "name": "Volume Weighted Moving Average (VWMA)",
    "category": "averages",
    "overlay": true,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 20
      },
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "close"
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "hma",
    "name": "Hull Moving Average (HMA)",
    "category": "averages",
    "overlay": true,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 20
      },
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "close"
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "dema",
    "name": "Double EMA (DEMA)",
    "category": "averages",
    "overlay": true,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 20
      },
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "close"
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "tema",
    "name": "Triple EMA (TEMA)",
    "category": "averages",
    "overlay": true,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 20
      },
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "close"
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "smma",
    "name": "Smoothed Moving Average (SMMA / RMA)",
    "category": "averages",
    "overlay": true,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 20
      },
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "close"
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "alma",
    "name": "Arnaud Legoux Moving Average (ALMA)",
    "category": "averages",
    "overlay": true,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 20
      },
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "close"
      },
      {
        "key": "offset",
        "label": "Offset",
        "type": "float",
        "default": 0.85
      },
      {
        "key": "sigma",
        "label": "Sigma",
        "type": "float",
        "default": 6
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "lsma",
    "name": "Least Squares Moving Average (LSMA)",
    "category": "averages",
    "overlay": true,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 20
      },
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "close"
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "mcginley",
    "name": "McGinley Dynamic",
    "category": "averages",
    "overlay": true,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 14
      },
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "close"
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "macross",
    "name": "MA Cross",
    "category": "averages",
    "overlay": true,
    "inputs": [
      {
        "key": "fast",
        "label": "Fast length",
        "type": "int",
        "default": 9
      },
      {
        "key": "slow",
        "label": "Slow length",
        "type": "int",
        "default": 21
      },
      {
        "key": "type",
        "label": "Type",
        "type": "select",
        "default": "EMA",
        "options": [
          "EMA",
          "SMA"
        ]
      },
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "close"
      }
    ],
    "outputs": [
      "fast",
      "slow"
    ]
  },
  {
    "id": "ribbon",
    "name": "Moving Average Ribbon",
    "category": "averages",
    "overlay": true,
    "inputs": [
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "close"
      }
    ],
    "outputs": [
      "m20",
      "m50",
      "m100",
      "m200"
    ]
  },
  {
    "id": "guppy",
    "name": "Guppy Multiple Moving Average",
    "category": "averages",
    "overlay": true,
    "inputs": [],
    "outputs": [
      "ema3",
      "ema5",
      "ema8",
      "ema10",
      "ema12",
      "ema15",
      "ema30",
      "ema35",
      "ema40",
      "ema45",
      "ema50",
      "ema60"
    ]
  },
  {
    "id": "vwap",
    "name": "Volume Weighted Average Price (VWAP)",
    "category": "averages",
    "overlay": true,
    "inputs": [
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "hlc3"
      },
      {
        "key": "anchor",
        "label": "Anchor",
        "type": "select",
        "default": "day",
        "options": [
          "day",
          "week",
          "month",
          "year"
        ]
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "avwap",
    "name": "Anchored VWAP",
    "category": "averages",
    "overlay": true,
    "inputs": [
      {
        "key": "anchor",
        "label": "Anchor",
        "type": "time",
        "default": 0
      },
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "hlc3"
      },
      {
        "key": "band1",
        "label": "Band 1 (StdDev, 0 = off)",
        "type": "float",
        "default": 1
      },
      {
        "key": "band2",
        "label": "Band 2 (StdDev, 0 = off)",
        "type": "float",
        "default": 2
      }
    ],
    "outputs": [
      "value",
      "upper1",
      "lower1",
      "upper2",
      "lower2"
    ]
  },
  {
    "id": "twap",
    "name": "Time Weighted Average Price (TWAP)",
    "category": "averages",
    "overlay": true,
    "inputs": [
      {
        "key": "anchor",
        "label": "Anchor",
        "type": "select",
        "default": "day",
        "options": [
          "day",
          "week",
          "month"
        ]
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "bb",
    "name": "Bollinger Bands",
    "category": "bands",
    "overlay": true,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 20
      },
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "close"
      },
      {
        "key": "mult",
        "label": "StdDev",
        "type": "float",
        "default": 2
      }
    ],
    "outputs": [
      "upper",
      "basis",
      "lower"
    ]
  },
  {
    "id": "bbpb",
    "name": "Bollinger Bands %B",
    "category": "bands",
    "overlay": false,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 20
      },
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "close"
      },
      {
        "key": "mult",
        "label": "StdDev",
        "type": "float",
        "default": 2
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "bbw",
    "name": "Bollinger BandWidth",
    "category": "bands",
    "overlay": false,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 20
      },
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "close"
      },
      {
        "key": "mult",
        "label": "StdDev",
        "type": "float",
        "default": 2
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "bbtrend",
    "name": "BBTrend",
    "category": "bands",
    "overlay": false,
    "inputs": [
      {
        "key": "short",
        "label": "Short length",
        "type": "int",
        "default": 20
      },
      {
        "key": "long",
        "label": "Long length",
        "type": "int",
        "default": 50
      },
      {
        "key": "mult",
        "label": "StdDev",
        "type": "float",
        "default": 2
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "kc",
    "name": "Keltner Channels",
    "category": "bands",
    "overlay": true,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 20
      },
      {
        "key": "mult",
        "label": "Multiplier",
        "type": "float",
        "default": 2
      },
      {
        "key": "atrLength",
        "label": "ATR length",
        "type": "int",
        "default": 10
      },
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "close"
      }
    ],
    "outputs": [
      "upper",
      "basis",
      "lower"
    ]
  },
  {
    "id": "donchian",
    "name": "Donchian Channels",
    "category": "bands",
    "overlay": true,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 20
      }
    ],
    "outputs": [
      "upper",
      "basis",
      "lower"
    ]
  },
  {
    "id": "envelope",
    "name": "Envelope",
    "category": "bands",
    "overlay": true,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 20
      },
      {
        "key": "percent",
        "label": "Percent",
        "type": "float",
        "default": 10
      },
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "close"
      }
    ],
    "outputs": [
      "upper",
      "basis",
      "lower"
    ]
  },
  {
    "id": "atr",
    "name": "Average True Range (ATR)",
    "category": "bands",
    "overlay": false,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 14
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "stdev",
    "name": "Standard Deviation",
    "category": "bands",
    "overlay": false,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 20
      },
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "close"
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "hv",
    "name": "Historical Volatility",
    "category": "bands",
    "overlay": false,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 10
      },
      {
        "key": "annual",
        "label": "Periods per year",
        "type": "int",
        "default": 365
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "rvi",
    "name": "Relative Volatility Index",
    "category": "bands",
    "overlay": false,
    "inputs": [
      {
        "key": "length",
        "label": "StdDev length",
        "type": "int",
        "default": 10
      },
      {
        "key": "smoothing",
        "label": "Smoothing length",
        "type": "int",
        "default": 14
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "rsi",
    "name": "Relative Strength Index (RSI)",
    "category": "momentum",
    "overlay": false,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 14
      },
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "close"
      },
      {
        "key": "maLength",
        "label": "Smoothing (SMA, 0 = off)",
        "type": "int",
        "default": 14
      }
    ],
    "outputs": [
      "value",
      "ma"
    ]
  },
  {
    "id": "rsibars",
    "name": "RSI Candle Colours",
    "category": "momentum",
    "overlay": true,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 14
      },
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "close"
      },
      {
        "key": "z1",
        "label": "Zone 1 below",
        "type": "float",
        "default": 20
      },
      {
        "key": "z2",
        "label": "Zone 2 below",
        "type": "float",
        "default": 30
      },
      {
        "key": "z3",
        "label": "Zone 3 below",
        "type": "float",
        "default": 50
      },
      {
        "key": "z4",
        "label": "Zone 4 below",
        "type": "float",
        "default": 70
      },
      {
        "key": "z5",
        "label": "Zone 5 below (zone 6 above)",
        "type": "float",
        "default": 80
      }
    ],
    "outputs": []
  },
  {
    "id": "crsi",
    "name": "CRSI",
    "category": "momentum",
    "overlay": false,
    "inputs": [
      {
        "key": "rsiLength",
        "label": "RSI length",
        "type": "int",
        "default": 3
      },
      {
        "key": "streakLength",
        "label": "Up/Down length",
        "type": "int",
        "default": 2
      },
      {
        "key": "rankLength",
        "label": "ROC percent rank",
        "type": "int",
        "default": 100
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "stoch",
    "name": "Stochastic",
    "category": "momentum",
    "overlay": false,
    "inputs": [
      {
        "key": "k",
        "label": "%K length",
        "type": "int",
        "default": 14
      },
      {
        "key": "smoothK",
        "label": "%K smoothing",
        "type": "int",
        "default": 1
      },
      {
        "key": "d",
        "label": "%D smoothing",
        "type": "int",
        "default": 3
      }
    ],
    "outputs": [
      "k",
      "d"
    ]
  },
  {
    "id": "stochrsi",
    "name": "Stochastic RSI",
    "category": "momentum",
    "overlay": false,
    "inputs": [
      {
        "key": "smoothK",
        "label": "K",
        "type": "int",
        "default": 3
      },
      {
        "key": "smoothD",
        "label": "D",
        "type": "int",
        "default": 3
      },
      {
        "key": "rsiLength",
        "label": "RSI length",
        "type": "int",
        "default": 14
      },
      {
        "key": "stochLength",
        "label": "Stochastic length",
        "type": "int",
        "default": 14
      },
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "close"
      }
    ],
    "outputs": [
      "k",
      "d"
    ]
  },
  {
    "id": "macd",
    "name": "MACD",
    "category": "momentum",
    "overlay": false,
    "inputs": [
      {
        "key": "fast",
        "label": "Fast length",
        "type": "int",
        "default": 12
      },
      {
        "key": "slow",
        "label": "Slow length",
        "type": "int",
        "default": 26
      },
      {
        "key": "signal",
        "label": "Signal smoothing",
        "type": "int",
        "default": 9
      },
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "close"
      }
    ],
    "outputs": [
      "hist",
      "macd",
      "signal"
    ]
  },
  {
    "id": "cci",
    "name": "Commodity Channel Index (CCI)",
    "category": "momentum",
    "overlay": false,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 20
      },
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "hlc3"
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "willr",
    "name": "Williams %R",
    "category": "momentum",
    "overlay": false,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 14
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "fisher",
    "name": "Fisher Transform",
    "category": "momentum",
    "overlay": false,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 9
      }
    ],
    "outputs": [
      "fisher",
      "trigger"
    ]
  },
  {
    "id": "roc",
    "name": "Rate Of Change (ROC)",
    "category": "momentum",
    "overlay": false,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 9
      },
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "close"
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "mom",
    "name": "Momentum",
    "category": "momentum",
    "overlay": false,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 10
      },
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "close"
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "mfi",
    "name": "Money Flow Index (MFI)",
    "category": "momentum",
    "overlay": false,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 14
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "cmo",
    "name": "Chande Momentum Oscillator",
    "category": "momentum",
    "overlay": false,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 9
      },
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "close"
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "rci",
    "name": "Rank Correlation Index",
    "category": "momentum",
    "overlay": false,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 9
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "trix",
    "name": "TRIX",
    "category": "momentum",
    "overlay": false,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 18
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "ao",
    "name": "Awesome Oscillator",
    "category": "momentum",
    "overlay": false,
    "inputs": [],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "uo",
    "name": "Ultimate Oscillator",
    "category": "momentum",
    "overlay": false,
    "inputs": [
      {
        "key": "fast",
        "label": "Fast",
        "type": "int",
        "default": 7
      },
      {
        "key": "middle",
        "label": "Middle",
        "type": "int",
        "default": 14
      },
      {
        "key": "slow",
        "label": "Slow",
        "type": "int",
        "default": 28
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "tsi",
    "name": "True Strength Index",
    "category": "momentum",
    "overlay": false,
    "inputs": [
      {
        "key": "long",
        "label": "Long length",
        "type": "int",
        "default": 25
      },
      {
        "key": "short",
        "label": "Short length",
        "type": "int",
        "default": 13
      },
      {
        "key": "signal",
        "label": "Signal length",
        "type": "int",
        "default": 13
      }
    ],
    "outputs": [
      "value",
      "signal"
    ]
  },
  {
    "id": "smiergodic",
    "name": "SMI Ergodic Indicator/Oscillator",
    "category": "momentum",
    "overlay": false,
    "inputs": [
      {
        "key": "long",
        "label": "Long length",
        "type": "int",
        "default": 20
      },
      {
        "key": "short",
        "label": "Short length",
        "type": "int",
        "default": 5
      },
      {
        "key": "signal",
        "label": "Signal length",
        "type": "int",
        "default": 5
      }
    ],
    "outputs": [
      "osc",
      "smi",
      "signal"
    ]
  },
  {
    "id": "ppo",
    "name": "Price Oscillator (PPO)",
    "category": "momentum",
    "overlay": false,
    "inputs": [
      {
        "key": "fast",
        "label": "Fast",
        "type": "int",
        "default": 12
      },
      {
        "key": "slow",
        "label": "Slow",
        "type": "int",
        "default": 26
      },
      {
        "key": "signal",
        "label": "Signal",
        "type": "int",
        "default": 9
      },
      {
        "key": "source",
        "label": "Source",
        "type": "source",
        "default": "close"
      }
    ],
    "outputs": [
      "value",
      "signal"
    ]
  },
  {
    "id": "coppock",
    "name": "Coppock Curve",
    "category": "momentum",
    "overlay": false,
    "inputs": [
      {
        "key": "wma",
        "label": "WMA length",
        "type": "int",
        "default": 10
      },
      {
        "key": "long",
        "label": "Long ROC",
        "type": "int",
        "default": 14
      },
      {
        "key": "short",
        "label": "Short ROC",
        "type": "int",
        "default": 11
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "kst",
    "name": "Know Sure Thing",
    "category": "momentum",
    "overlay": false,
    "inputs": [
      {
        "key": "roc1",
        "label": "ROC 1",
        "type": "int",
        "default": 10
      },
      {
        "key": "roc2",
        "label": "ROC 2",
        "type": "int",
        "default": 15
      },
      {
        "key": "roc3",
        "label": "ROC 3",
        "type": "int",
        "default": 20
      },
      {
        "key": "roc4",
        "label": "ROC 4",
        "type": "int",
        "default": 30
      },
      {
        "key": "sma1",
        "label": "SMA 1",
        "type": "int",
        "default": 10
      },
      {
        "key": "sma2",
        "label": "SMA 2",
        "type": "int",
        "default": 10
      },
      {
        "key": "sma3",
        "label": "SMA 3",
        "type": "int",
        "default": 10
      },
      {
        "key": "sma4",
        "label": "SMA 4",
        "type": "int",
        "default": 15
      },
      {
        "key": "signal",
        "label": "Signal length",
        "type": "int",
        "default": 9
      }
    ],
    "outputs": [
      "kst",
      "signal"
    ]
  },
  {
    "id": "dpo",
    "name": "Detrended Price Oscillator",
    "category": "momentum",
    "overlay": false,
    "inputs": [
      {
        "key": "length",
        "label": "Period",
        "type": "int",
        "default": 21
      },
      {
        "key": "centered",
        "label": "Centered",
        "type": "select",
        "default": "Off",
        "options": [
          "Off",
          "On"
        ]
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "elder",
    "name": "Elder Ray (Bull/Bear Power)",
    "category": "momentum",
    "overlay": false,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 13
      }
    ],
    "outputs": [
      "bull",
      "bear"
    ]
  },
  {
    "id": "bop",
    "name": "Balance of Power",
    "category": "momentum",
    "overlay": false,
    "inputs": [],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "rvgi",
    "name": "Relative Vigor Index",
    "category": "momentum",
    "overlay": false,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 10
      }
    ],
    "outputs": [
      "value",
      "signal"
    ]
  },
  {
    "id": "dmi",
    "name": "Directional Movement (DMI / ADX)",
    "category": "trend",
    "overlay": false,
    "inputs": [
      {
        "key": "diLength",
        "label": "DI length",
        "type": "int",
        "default": 14
      },
      {
        "key": "adxSmoothing",
        "label": "ADX smoothing",
        "type": "int",
        "default": 14
      }
    ],
    "outputs": [
      "adx",
      "plus",
      "minus"
    ]
  },
  {
    "id": "adx",
    "name": "Average Directional Index (ADX)",
    "category": "trend",
    "overlay": false,
    "inputs": [
      {
        "key": "diLength",
        "label": "DI length",
        "type": "int",
        "default": 14
      },
      {
        "key": "adxSmoothing",
        "label": "ADX smoothing",
        "type": "int",
        "default": 14
      }
    ],
    "outputs": [
      "adx"
    ]
  },
  {
    "id": "aroon",
    "name": "Aroon",
    "category": "trend",
    "overlay": false,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 14
      }
    ],
    "outputs": [
      "up",
      "down"
    ]
  },
  {
    "id": "vortex",
    "name": "Vortex Indicator",
    "category": "trend",
    "overlay": false,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 14
      }
    ],
    "outputs": [
      "plus",
      "minus"
    ]
  },
  {
    "id": "chop",
    "name": "Choppiness Index",
    "category": "trend",
    "overlay": false,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 14
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "chopzone",
    "name": "Chop Zone",
    "category": "trend",
    "overlay": false,
    "inputs": [],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "trendstrength",
    "name": "Trend Strength Index",
    "category": "trend",
    "overlay": false,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 14
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "mass",
    "name": "Mass Index",
    "category": "trend",
    "overlay": false,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 10
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "psar",
    "name": "Parabolic SAR",
    "category": "trend",
    "overlay": true,
    "inputs": [
      {
        "key": "start",
        "label": "Start",
        "type": "float",
        "default": 0.02
      },
      {
        "key": "inc",
        "label": "Increment",
        "type": "float",
        "default": 0.02
      },
      {
        "key": "max",
        "label": "Max value",
        "type": "float",
        "default": 0.2
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "supertrend",
    "name": "Supertrend",
    "category": "trend",
    "overlay": true,
    "inputs": [
      {
        "key": "atrLength",
        "label": "ATR length",
        "type": "int",
        "default": 10
      },
      {
        "key": "factor",
        "label": "Factor",
        "type": "float",
        "default": 3
      }
    ],
    "outputs": [
      "up",
      "down"
    ]
  },
  {
    "id": "vstop",
    "name": "Volatility Stop",
    "category": "trend",
    "overlay": true,
    "inputs": [
      {
        "key": "length",
        "label": "ATR length",
        "type": "int",
        "default": 20
      },
      {
        "key": "factor",
        "label": "Factor",
        "type": "float",
        "default": 2
      }
    ],
    "outputs": [
      "up",
      "down"
    ]
  },
  {
    "id": "cks",
    "name": "Chande Kroll Stop",
    "category": "trend",
    "overlay": true,
    "inputs": [
      {
        "key": "p",
        "label": "ATR length (p)",
        "type": "int",
        "default": 10
      },
      {
        "key": "x",
        "label": "ATR multiplier (x)",
        "type": "float",
        "default": 1
      },
      {
        "key": "q",
        "label": "Stop length (q)",
        "type": "int",
        "default": 9
      }
    ],
    "outputs": [
      "stopLong",
      "stopShort"
    ]
  },
  {
    "id": "ichimoku",
    "name": "Ichimoku Cloud",
    "category": "trend",
    "overlay": true,
    "inputs": [
      {
        "key": "conversion",
        "label": "Conversion line",
        "type": "int",
        "default": 9
      },
      {
        "key": "base",
        "label": "Base line",
        "type": "int",
        "default": 26
      },
      {
        "key": "spanB",
        "label": "Leading span B",
        "type": "int",
        "default": 52
      },
      {
        "key": "displacement",
        "label": "Lagging span",
        "type": "int",
        "default": 26
      }
    ],
    "outputs": [
      "conversion",
      "base",
      "lagging",
      "spanA",
      "spanB"
    ]
  },
  {
    "id": "alligator",
    "name": "Williams Alligator",
    "category": "trend",
    "overlay": true,
    "inputs": [
      {
        "key": "jawLength",
        "label": "Jaw length",
        "type": "int",
        "default": 13
      },
      {
        "key": "jawOffset",
        "label": "Jaw offset",
        "type": "int",
        "default": 8
      },
      {
        "key": "teethLength",
        "label": "Teeth length",
        "type": "int",
        "default": 8
      },
      {
        "key": "teethOffset",
        "label": "Teeth offset",
        "type": "int",
        "default": 5
      },
      {
        "key": "lipsLength",
        "label": "Lips length",
        "type": "int",
        "default": 5
      },
      {
        "key": "lipsOffset",
        "label": "Lips offset",
        "type": "int",
        "default": 3
      }
    ],
    "outputs": [
      "jaw",
      "teeth",
      "lips"
    ]
  },
  {
    "id": "pivots",
    "name": "Pivot Points Standard",
    "category": "trend",
    "overlay": true,
    "inputs": [
      {
        "key": "period",
        "label": "Pivot period",
        "type": "select",
        "default": "auto",
        "options": [
          "auto",
          "day",
          "week",
          "month",
          "year"
        ]
      }
    ],
    "outputs": [
      "r3",
      "r2",
      "r1",
      "p",
      "s1",
      "s2",
      "s3"
    ]
  },
  {
    "id": "pdhl",
    "name": "Previous Day High/Low",
    "category": "trend",
    "overlay": true,
    "inputs": [
      {
        "key": "period",
        "label": "Previous",
        "type": "select",
        "default": "day",
        "options": [
          "day",
          "week",
          "month"
        ]
      }
    ],
    "outputs": [
      "high",
      "low"
    ]
  },
  {
    "id": "pivotshl",
    "name": "Pivot Points High Low",
    "category": "trend",
    "overlay": true,
    "inputs": [
      {
        "key": "left",
        "label": "Bars to the left",
        "type": "int",
        "default": 10
      },
      {
        "key": "right",
        "label": "Bars to the right",
        "type": "int",
        "default": 10
      }
    ],
    "outputs": []
  },
  {
    "id": "zigzag",
    "name": "Zig Zag",
    "category": "trend",
    "overlay": true,
    "inputs": [
      {
        "key": "deviation",
        "label": "Deviation (%)",
        "type": "float",
        "default": 5
      },
      {
        "key": "depth",
        "label": "Depth",
        "type": "int",
        "default": 10
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "volume",
    "name": "Volume",
    "category": "volume",
    "overlay": false,
    "inputs": [
      {
        "key": "maLength",
        "label": "MA length (0 = off)",
        "type": "int",
        "default": 20
      }
    ],
    "outputs": [
      "value",
      "ma"
    ]
  },
  {
    "id": "obv",
    "name": "On Balance Volume (OBV)",
    "category": "volume",
    "overlay": false,
    "inputs": [],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "cmf",
    "name": "Chaikin Money Flow",
    "category": "volume",
    "overlay": false,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 20
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "ad",
    "name": "Accumulation/Distribution",
    "category": "volume",
    "overlay": false,
    "inputs": [],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "chaikinosc",
    "name": "Chaikin Oscillator",
    "category": "volume",
    "overlay": false,
    "inputs": [
      {
        "key": "fast",
        "label": "Fast length",
        "type": "int",
        "default": 3
      },
      {
        "key": "slow",
        "label": "Slow length",
        "type": "int",
        "default": 10
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "pvt",
    "name": "Price Volume Trend",
    "category": "volume",
    "overlay": false,
    "inputs": [],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "eom",
    "name": "Ease of Movement",
    "category": "volume",
    "overlay": false,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 14
      },
      {
        "key": "divisor",
        "label": "Divisor",
        "type": "int",
        "default": 10000
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "efi",
    "name": "Elder Force Index",
    "category": "volume",
    "overlay": false,
    "inputs": [
      {
        "key": "length",
        "label": "Length",
        "type": "int",
        "default": 13
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "kvo",
    "name": "Klinger Oscillator",
    "category": "volume",
    "overlay": false,
    "inputs": [
      {
        "key": "fast",
        "label": "Fast length",
        "type": "int",
        "default": 34
      },
      {
        "key": "slow",
        "label": "Slow length",
        "type": "int",
        "default": 55
      },
      {
        "key": "signal",
        "label": "Signal length",
        "type": "int",
        "default": 13
      }
    ],
    "outputs": [
      "kvo",
      "signal"
    ]
  },
  {
    "id": "volosc",
    "name": "Volume Oscillator",
    "category": "volume",
    "overlay": false,
    "inputs": [
      {
        "key": "short",
        "label": "Short length",
        "type": "int",
        "default": 5
      },
      {
        "key": "long",
        "label": "Long length",
        "type": "int",
        "default": 10
      }
    ],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "netvol",
    "name": "Net Volume",
    "category": "volume",
    "overlay": false,
    "inputs": [],
    "outputs": [
      "value"
    ]
  },
  {
    "id": "markov",
    "name": "Markov Regime (bull, bear, sideways)",
    "category": "trend",
    "overlay": false,
    "inputs": [
      {
        "key": "lookback",
        "label": "Trailing return (bars)",
        "type": "int",
        "default": 20
      },
      {
        "key": "threshold",
        "label": "Bull/bear threshold %",
        "type": "float",
        "default": 5
      },
      {
        "key": "minHistory",
        "label": "Transitions before odds show",
        "type": "int",
        "default": 50
      }
    ],
    "outputs": [
      "signal",
      "pbull",
      "pbear"
    ]
  },
  {
    "id": "vpvr",
    "name": "Volume Profile, visible range (VPVR)",
    "category": "profiles",
    "overlay": true,
    "inputs": [
      {
        "key": "rows",
        "label": "Rows",
        "type": "int",
        "default": 24
      },
      {
        "key": "width",
        "label": "Width (% of chart)",
        "type": "int",
        "default": 30
      },
      {
        "key": "valueArea",
        "label": "Value area %",
        "type": "int",
        "default": 70
      }
    ],
    "outputs": []
  },
  {
    "id": "svp",
    "name": "Session Volume Profile (SVP)",
    "category": "profiles",
    "overlay": true,
    "inputs": [
      {
        "key": "period",
        "label": "Session",
        "type": "select",
        "default": "Auto",
        "options": [
          "Auto",
          "Day",
          "Week",
          "Month"
        ]
      },
      {
        "key": "rows",
        "label": "Rows",
        "type": "int",
        "default": 24
      },
      {
        "key": "width",
        "label": "Width (% of session)",
        "type": "int",
        "default": 70
      },
      {
        "key": "valueArea",
        "label": "Value area %",
        "type": "int",
        "default": 70
      }
    ],
    "outputs": []
  },
  {
    "id": "frvp",
    "name": "Volume Profile, fixed range / anchored (FRVP)",
    "category": "profiles",
    "overlay": true,
    "inputs": [
      {
        "key": "from",
        "label": "Start",
        "type": "time",
        "default": 0
      },
      {
        "key": "to",
        "label": "End (empty = latest bar)",
        "type": "time",
        "default": 0
      },
      {
        "key": "rows",
        "label": "Rows",
        "type": "int",
        "default": 24
      },
      {
        "key": "width",
        "label": "Width (% of range)",
        "type": "int",
        "default": 70
      },
      {
        "key": "valueArea",
        "label": "Value area %",
        "type": "int",
        "default": 70
      }
    ],
    "outputs": []
  },
  {
    "id": "patterns",
    "name": "Candlestick Patterns",
    "category": "patterns",
    "overlay": true,
    "inputs": [],
    "outputs": []
  },
  {
    "id": "fractals",
    "name": "Williams Fractals",
    "category": "patterns",
    "overlay": true,
    "inputs": [
      {
        "key": "periods",
        "label": "Periods",
        "type": "int",
        "default": 2
      }
    ],
    "outputs": []
  }
];
